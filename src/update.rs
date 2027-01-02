//! Updates from GitHub releases: a release from the newest one, a nightly build from the one that holds the newest nightly
//! build, each signed with a key of its own that the other doesn't accept. Every release carries `latest.json`, listing its version and the SHA-256 of each file,
//! and `latest.json.sig`, an Ed25519 signature of that list. Nothing is installed unless the signature matches the key
//! built in here and the file matches its hash. How an update lands depends on how the program was installed:
//!
//! - Installed for one person: installed silently when the program closes.
//! - Installed for the whole machine: a scheduled task runs `--update-service` as SYSTEM and installs it once no copy is
//!   running, so nobody sees an admin prompt.
//! - Portable, AppImage or macOS app: the program replaces itself, which takes effect on the next start.
//! - Linux packages: the person is told, and asked for their password when they choose to install.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};

use daleris_integration::app::{ID, NAME, NIGHTLY};
use daleris_integration::by_build;

use crate::i18n::tr;

/// A nightly build is numbered by when it was made: year, month, and day with the hour, as in 26.12.2903.
pub const CURRENT: &str = match NIGHTLY {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};
pub const PROJECT: &str = "https://github.com/MyDrift-user/daleris";
pub const RELEASES: &str = "https://github.com/MyDrift-user/daleris/releases";
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);
/// Long enough that a check doesn't compete with starting up.
const FIRST_CHECK_AFTER: Duration = Duration::from_secs(20);
/// The public half of the key that signs releases. The private half is a GitHub secret.
#[cfg_attr(feature = "update-test", allow(dead_code))]
const PUBLIC_KEY: [u8; 32] = [0x9c, 0x15, 0x85, 0x04, 0x5a, 0x56, 0x53, 0xf1, 0x50, 0x60, 0xd8, 0x08, 0x7b, 0xdf, 0xa5, 0x9b, 0xc6, 0x92, 0x77, 0x13, 0x17, 0x62, 0x04, 0x65, 0x5c, 0x95, 0x08, 0xd9, 0x18, 0x3a, 0xc8, 0x2b];
/// A second key, kept offline and never used, so a leaked main key can be replaced: a release signed with this one
/// can still reach every copy, and leave the leaked key out from then on.
#[cfg_attr(feature = "update-test", allow(dead_code))]
const BACKUP_PUBLIC_KEY: [u8; 32] = [0xfe, 0x59, 0xb6, 0xe3, 0x3e, 0x36, 0xa4, 0x88, 0xc6, 0x46, 0xd6, 0x66, 0xfa, 0xd4, 0xf7, 0xc7, 0x60, 0x75, 0x84, 0x1c, 0xcc, 0x9b, 0xd3, 0x8d, 0x0e, 0x44, 0x29, 0x0f, 0xb7, 0xe4, 0x0e, 0x04];

/// The one for nightly builds, which nobody approves one by one: it can't sign a release.
#[cfg_attr(feature = "update-test", allow(dead_code))]
const NIGHTLY_PUBLIC_KEY: [u8; 32] = [0x7d, 0xb8, 0x36, 0x04, 0x21, 0xa4, 0x5f, 0xf9, 0x97, 0x47, 0xef, 0x3d, 0xa6, 0x22, 0x63, 0x90, 0x0b, 0xb8, 0xe8, 0xde, 0x01, 0xe5, 0x28, 0x9f, 0x2b, 0x72, 0x40, 0x88, 0xc0, 0x63, 0xc7, 0x33];

/// The `update-test` feature is only for the release workflow's update test, which must not depend on the real key.
/// A program built with it trusts this published key, and is never released: the release job checks that the program
/// it publishes accepts the real signature.
#[cfg(feature = "update-test")]
const TEST_SEED: [u8; 32] = [7; 32];

#[cfg(feature = "update-test")]
fn trusted_keys() -> Vec<[u8; 32]> {
    vec![ed25519_dalek::SigningKey::from_bytes(&TEST_SEED).verifying_key().to_bytes()]
}

#[cfg(not(feature = "update-test"))]
fn trusted_keys() -> Vec<[u8; 32]> {
    vec![by_build!(PUBLIC_KEY, NIGHTLY_PUBLIC_KEY), BACKUP_PUBLIC_KEY]
}

// ---------------------------------------------------------------- versions and the signed list

/// (major, minor, patch), so they compare as numbers. None for anything else.
fn parse_version(v: &str) -> Option<(u32, u32, u32)> {
    let mut parts = v.trim().trim_start_matches('v').split('.');
    let t = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    parts.next().is_none().then_some(t)
}

fn is_newer(candidate: &str, than: &str) -> bool {
    matches!((parse_version(candidate), parse_version(than)), (Some(a), Some(b)) if a > b)
}

#[derive(Debug, PartialEq)]
struct Manifest {
    version: String,
    /// (file name, SHA-256 in lowercase hex)
    files: Vec<(String, String)>,
}

/// Lines of `version 1.2.3` and `file <sha256> <name>`. Only called on a list whose signature checked out.
fn parse_manifest(text: &str) -> Option<Manifest> {
    let mut version = None;
    let mut files = Vec::new();
    for line in text.lines() {
        match line.split_once(' ') {
            Some(("version", v)) => version = Some(v.trim().to_string()),
            Some(("file", rest)) => {
                let (hash, name) = rest.split_once(' ')?;
                files.push((name.trim().to_string(), hash.trim().to_ascii_lowercase()));
            }
            _ => {}
        }
    }
    let version = version.filter(|v| parse_version(v).is_some())?;
    Some(Manifest { version, files })
}

fn signature_ok(key: &[u8; 32], text: &[u8], sig: &[u8]) -> bool {
    let (Ok(key), Ok(sig)) = (VerifyingKey::from_bytes(key), <[u8; 64]>::try_from(sig)) else { return false };
    key.verify_strict(text, &Signature::from_bytes(&sig)).is_ok()
}

fn verified_manifest(text: &[u8], sig: &[u8]) -> Result<Manifest, String> {
    if !trusted_keys().iter().any(|key| signature_ok(key, text, sig)) {
        return Err(tr("The update's signature doesn't match, so it was ignored").into());
    }
    std::str::from_utf8(text).ok().and_then(parse_manifest).ok_or_else(|| tr("The update's file list couldn't be read").to_string())
}

fn sha256_of(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = std::io::Read::read(&mut file, &mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

// ---------------------------------------------------------------- how this copy was installed

#[derive(Clone, Debug, PartialEq)]
pub enum Install {
    /// A setup.exe or MSI install in a folder this person can write to.
    PerUser { msi: bool },
    /// A setup.exe or MSI install for everyone, which the scheduled task keeps up to date.
    Machine { msi: bool },
    /// One file that can be replaced.
    Portable(PathBuf),
    AppImage(PathBuf),
    MacApp(PathBuf),
    /// Installed by a Linux package manager.
    LinuxPackage(LinuxPackager),
    /// Can't be changed from here, such as a plain program in a read-only folder.
    Unmanaged,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LinuxPackager {
    Apt,
    Dnf,
    Zypper,
    Pacman,
}

fn folder_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".daleris-write-test-{}", std::process::id()));
    let ok = std::fs::File::create(&probe).is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

/// The AppImage this program was started from, if it was.
fn own_appimage(exe: &Path) -> Option<PathBuf> {
    appimage_of(exe, Path::new(&std::env::var_os("APPDIR")?), std::env::var_os("APPIMAGE")?.into())
}

/// The variables also reach everything another AppImage starts, so they only count when the program really is in that
/// folder. `exe` has no links in it, but the folder's name can.
fn appimage_of(exe: &Path, dir: &Path, image: PathBuf) -> Option<PathBuf> {
    std::fs::canonicalize(dir).is_ok_and(|d| exe.starts_with(d)).then_some(image)
}

/// Where this program is for somebody who starts it later: an AppImage runs from a folder that's only there while it
/// does, and Linux adds something to the path once an update has put a new file in the old one's place.
pub fn program() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if let Some(image) = own_appimage(&exe) {
        return Some(image);
    }
    let new = exe.to_str().and_then(|p| p.strip_suffix(" (deleted)")).filter(|_| cfg!(target_os = "linux")).map(PathBuf::from);
    Some(new.unwrap_or(exe))
}

pub fn detect() -> Install {
    let Ok(exe) = std::env::current_exe() else { return Install::Unmanaged };
    let Some(dir) = exe.parent().map(Path::to_path_buf) else { return Install::Unmanaged };
    if cfg!(windows) {
        // the installers add the licence as LICENSE.txt, which the portable program doesn't have next to it
        if dir.join("LICENSE.txt").exists() {
            let msi = !dir.join("unins000.exe").exists();
            // PC-wide installs are marked: being able to write to the folder says nothing, as admins and SYSTEM can
            let machine = dir.join("machine-install.txt").exists() || !folder_writable(&dir);
            return if machine { Install::Machine { msi } } else { Install::PerUser { msi } };
        }
        return if folder_writable(&dir) { Install::Portable(exe) } else { Install::Unmanaged };
    }
    if let Some(image) = own_appimage(&exe) {
        return Install::AppImage(image);
    }
    if cfg!(target_os = "macos") {
        if let Some(app) = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")) {
            return Install::MacApp(app.to_path_buf());
        }
    }
    if exe.starts_with("/usr") {
        let has = |tool: &str| ["/usr/bin", "/bin"].iter().any(|d| Path::new(d).join(tool).exists());
        return match () {
            _ if has("apt-get") => Install::LinuxPackage(LinuxPackager::Apt),
            _ if has("zypper") => Install::LinuxPackage(LinuxPackager::Zypper),
            _ if has("dnf") => Install::LinuxPackage(LinuxPackager::Dnf),
            _ if has("pacman") => Install::LinuxPackage(LinuxPackager::Pacman),
            _ => Install::Unmanaged,
        };
    }
    if folder_writable(&dir) {
        Install::Portable(exe)
    } else {
        Install::Unmanaged
    }
}

/// The ending of the release file this install needs, after `daleris-v1.2.3-` or `daleris-nightly-v26.12.2903-`.
fn asset_suffix(install: &Install) -> Option<String> {
    let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
    Some(match install {
        Install::PerUser { msi: true } | Install::Machine { msi: true } => "windows-x64.msi".into(),
        Install::PerUser { msi: false } | Install::Machine { msi: false } => "windows-x64-setup.exe".into(),
        Install::Portable(_) if cfg!(windows) => "windows-x64-portable.exe".into(),
        Install::Portable(_) if cfg!(target_os = "macos") => format!("macos-{arch}"),
        Install::Portable(_) => format!("linux-{arch}"),
        Install::AppImage(_) => format!("linux-{arch}.AppImage"),
        Install::MacApp(_) => format!("macos-{arch}.dmg"),
        Install::LinuxPackage(LinuxPackager::Apt) => format!("linux-{arch}.deb"),
        Install::LinuxPackage(LinuxPackager::Dnf | LinuxPackager::Zypper) => format!("linux-{arch}.rpm"),
        Install::LinuxPackage(LinuxPackager::Pacman) => format!("linux-{arch}.pkg.tar.zst"),
        Install::Unmanaged => return None,
    })
}

// ---------------------------------------------------------------- downloading

pub fn hidden(tool: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(tool);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // no console window
    }
    c
}

/// The tools come from the system folder by full path, as this also runs as SYSTEM.
#[cfg(windows)]
pub fn system_tool(name: &str) -> String {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    format!(r"{root}\System32\{name}.exe")
}

#[cfg(not(windows))]
pub fn system_tool(name: &str) -> String {
    name.to_string()
}

/// Test hook: DALERIS_TEST_UPDATE_URL points at another server. Everything must still be signed by the real key.
fn base_url(service: bool) -> Option<String> {
    // the update task has no environment of its own to set, so a test build reads the address from a file
    #[cfg(feature = "update-test")]
    if let Ok(url) = std::fs::read_to_string(if cfg!(windows) { r"C:\daleris-update-test.txt" } else { "/tmp/daleris-update-test.txt" }) {
        return Some(url.trim().to_string());
    }
    if service {
        return None;
    }
    std::env::var("DALERIS_TEST_UPDATE_URL").ok()
}

fn download(url: &str, to: &Path, tested: bool) -> Result<(), String> {
    let mut c = hidden(system_tool("curl"));
    // A stalled transfer gives up after a minute below 1 KB/s, and none takes more than an hour or 512 MB, so that
    // neither the updater's thread nor the scheduled task can be held up for good.
    c.args(["-fsSL", "--retry", "2", "--connect-timeout", "20", "--speed-limit", "1024", "--speed-time", "60", "--max-time", "3600", "--max-filesize", "536870912", "-o"]).arg(to).arg(url);
    if !tested {
        c.args(["--proto", "=https", "--proto-redir", "=https"]);
    }
    match c.status() {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(trf!("The download failed ({status})", status = s)),
        Err(e) => Err(trf!("Couldn't run curl: {error}", error = e)),
    }
}

fn updates_dir(service: bool) -> Option<PathBuf> {
    // The update task keeps its download in the install folder: only admins can swap a file there before it's installed.
    let dir = if service {
        std::env::current_exe().ok()?.parent()?.join("updates")
    } else {
        crate::util::log_dir()?.join("updates")
    };
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn fetch_manifest(dir: &Path, service: bool) -> Result<Manifest, String> {
    let test = base_url(service);
    let base = test.clone().map(|u| u.trim_end_matches('/').to_string()).unwrap_or_else(|| format!("{RELEASES}/{}", by_build!("latest/download", "download/nightly")));
    let (list, sig) = (dir.join("latest.json"), dir.join("latest.json.sig"));
    download(&format!("{base}/latest.json"), &list, test.is_some())?;
    download(&format!("{base}/latest.json.sig"), &sig, test.is_some())?;
    let read = |p: &Path| std::fs::read(p).map_err(|e| e.to_string());
    verified_manifest(&read(&list)?, &read(&sig)?)
}

/// Downloads the file this install needs and checks it against the signed list. Gives back its path and hash, for
/// checking again right before it runs.
fn fetch_asset(manifest: &Manifest, install: &Install, dir: &Path, service: bool) -> Result<(PathBuf, String), String> {
    let suffix = asset_suffix(install).ok_or(tr("This copy can't update itself"))?;
    let name = format!("{ID}-v{}-{suffix}", manifest.version);
    let hash = manifest.files.iter().find(|(n, _)| *n == name).map(|(_, h)| h.as_str()).ok_or_else(|| trf!("The release has no {name}", name = name))?;
    let path = dir.join(&name);
    if sha256_of(&path).as_deref() != Some(hash) {
        let test = base_url(service);
        let url = match &test {
            Some(base) => format!("{}/{name}", base.trim_end_matches('/')),
            // there's one release for all nightly builds, which holds the newest
            None if NIGHTLY.is_some() => format!("{RELEASES}/download/nightly/{name}"),
            None => format!("{RELEASES}/download/v{}/{name}", manifest.version),
        };
        download(&url, &path, test.is_some())?;
        if sha256_of(&path).as_deref() != Some(hash) {
            let _ = std::fs::remove_file(&path);
            return Err(tr("The downloaded update didn't match its signed checksum, so it was deleted").into());
        }
    }
    Ok((path, hash.to_string()))
}

/// Removes what earlier updates left behind.
fn clean_dir(dir: &Path, keep: Option<&Path>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if keep != Some(path.as_path()) && path.is_file() && !path.ends_with(TURN) {
            let _ = std::fs::remove_file(path);
        }
    }
}

const TURN: &str = "lock";

/// Waits until no other window is at its update: they all write the same files in this folder. The one after finds what
/// the one before downloaded. Held for as long as the file is.
fn take_turn(dir: &Path) -> Option<std::fs::File> {
    let f = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(dir.join(TURN)).ok()?;
    f.lock().ok().map(|()| f)
}

/// In the folder with the update while it waits for Daleris to be closed.
const WAITS: &str = "waits";
/// How long that counts: enough for the installer too, once everybody is gone.
const WAITS_FOR: Duration = Duration::from_secs(150);
/// How long the others have to go. The window kept ready for Win + E looks once a minute.
const GONE_WITHIN: Duration = Duration::from_secs(75);

fn update_waits(dir: &Path) -> bool {
    std::fs::metadata(dir.join(WAITS)).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e < WAITS_FOR))
}

/// Whether an update waits for this process to end, one that stays without a window: the one kept ready for Win + E and
/// the one that does the downloads. Not while a window is open, as it can't be installed then anyway.
pub fn in_the_way() -> bool {
    let own = crate::util::log_dir();
    let machine = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
    [own, machine].into_iter().flatten().any(|d| update_waits(&d.join("updates"))) && !crate::links::a_window_is_there()
}

/// Asks what stays without a window to go, and waits for all of Daleris to be closed. False if it still isn't, or if
/// somebody else waits already.
fn all_closed(dir: &Path, within: Duration, running: impl Fn() -> bool) -> bool {
    let note = dir.join(WAITS);
    let Ok(f) = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(&note) else { return !running() };
    if f.try_lock().is_err() {
        return false;
    }
    let _ = f.set_modified(std::time::SystemTime::now());
    let until = std::time::Instant::now() + within;
    while running() {
        if std::time::Instant::now() >= until {
            drop(f);
            let _ = std::fs::remove_file(&note);
            return false;
        }
        // it would see the note, but in this session it can be told at once
        #[cfg(windows)]
        if !crate::links::a_window_is_there() {
            daleris_integration::hookctl::READY.stop();
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    true
}

// ---------------------------------------------------------------- installing

/// What the installers need beyond their switches: an MSI goes to the default folder unless told where this copy is,
/// and neither can show what went wrong except in a log. Quoted by hand, as msiexec doesn't read a quoted `NAME=value`.
/// The log goes next to the installer: setup.exe is 32-bit, so it can't reach SYSTEM's own folder under System32 and
/// gives up when it can't write its log.
#[cfg(windows)]
fn add_installer_args(c: &mut Command, installer: &Path, msi: bool) {
    use std::os::windows::process::CommandExt;
    let log = installer.parent().map(|d| d.join("installer.log"));
    if msi {
        if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
            c.raw_arg(format!("APPLICATIONFOLDER=\"{}\"", dir.display()));
        }
        if let Some(log) = log {
            c.arg("/l*v").arg(log);
        }
    } else if let Some(log) = log {
        c.raw_arg(format!("/LOG=\"{}\"", log.display()));
    }
}

#[cfg(not(windows))]
fn add_installer_args(_: &mut Command, _: &Path, _: bool) {}

fn run_installer(installer: &Path, install: &Install) -> Result<Command, String> {
    let mut c;
    let msi = match install {
        Install::PerUser { msi: true } => {
            c = hidden(&system_tool("msiexec"));
            c.arg("/i").arg(installer).args(["/qn", "/norestart", "ALLUSERS=2", "MSIINSTALLPERUSER=1"]);
            true
        }
        Install::Machine { msi: true } => {
            c = hidden(&system_tool("msiexec"));
            c.arg("/i").arg(installer).args(["/qn", "/norestart", "ALLUSERS=1"]);
            true
        }
        Install::PerUser { msi: false } => {
            c = hidden(installer);
            c.args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CURRENTUSER"]);
            false
        }
        Install::Machine { msi: false } => {
            c = hidden(installer);
            c.args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/ALLUSERS"]);
            false
        }
        _ => return Err(tr("This copy isn't installed by an installer").into()),
    };
    add_installer_args(&mut c, installer, msi);
    Ok(c)
}

/// Puts `new` where `target` is, in one step: a complete copy next to it, on the disk, then renamed over it. Whatever
/// happens on the way, `target` is either the old program or the new one. A running program's file stays as it was
/// for as long as it runs.
#[cfg(unix)]
fn replace_file(target: &Path, new: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let name = target.file_name().ok_or_else(|| tr("This copy can't update itself").to_string())?;
    let fresh = target.with_file_name(format!(".{}.new", name.to_string_lossy()));
    let _ = std::fs::remove_file(&fresh);
    let placed = (|| -> std::io::Result<()> {
        std::fs::copy(new, &fresh)?;
        std::fs::set_permissions(&fresh, std::fs::Permissions::from_mode(0o755))?;
        std::fs::File::open(&fresh)?.sync_all()?;
        std::fs::rename(&fresh, target)
    })();
    if let Err(e) = placed {
        let _ = std::fs::remove_file(&fresh);
        return Err(e.to_string());
    }
    // the folder's entry too, so the rename survives a power cut
    if let Some(dir) = target.parent() {
        let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
    }
    Ok(())
}

/// What the running program is called once it's moved aside. A window that stays open for two updates still runs from the
/// first of these at the second.
const ASIDE: [&str; 2] = ["old", "older"];

/// Puts `new` where `target` is. A running program's file can be moved aside, but not overwritten.
#[cfg(windows)]
fn replace_file(target: &Path, new: &Path) -> Result<(), String> {
    let free = |p: &PathBuf| std::fs::remove_file(p).is_ok() || !p.exists();
    let old = ASIDE.iter().map(|e| target.with_extension(e)).find(free).unwrap_or_else(|| target.with_extension(ASIDE[0]));
    std::fs::rename(target, &old).map_err(|e| e.to_string())?;
    if let Err(e) = std::fs::copy(new, target) {
        let _ = std::fs::rename(&old, target);
        return Err(e.to_string());
    }
    Ok(())
}

/// Swaps the app in place from a disk image.
fn replace_mac_app(app: &Path, dmg: &Path) -> Result<(), String> {
    let output = hidden("hdiutil").args(["attach", "-nobrowse", "-readonly", "-plist"]).arg(dmg).output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&output.stdout).to_string();
    let volume = text.split("<string>").filter_map(|s| s.split("</string>").next()).find(|s| s.starts_with("/Volumes/")).ok_or(tr("Couldn't open the update's disk image"))?.to_string();
    let source = Path::new(&volume).join(format!("{NAME}.app"));
    let fresh = app.with_extension("new");
    let _ = std::fs::remove_dir_all(&fresh);
    let copied = hidden("ditto").arg(&source).arg(&fresh).status().is_ok_and(|s| s.success());
    let _ = hidden("hdiutil").args(["detach", "-quiet"]).arg(&volume).status();
    if !copied {
        return Err(tr("Couldn't copy the update into place").into());
    }
    let old = app.with_extension("old");
    let _ = std::fs::remove_dir_all(&old);
    std::fs::rename(app, &old).map_err(|e| e.to_string())?;
    std::fs::rename(&fresh, app).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

/// The file moved aside by a self-replacing update can only go once the old program has ended.
pub fn clean_after_update() {
    if let Ok(exe) = std::env::current_exe() {
        ASIDE.iter().for_each(|e| _ = std::fs::remove_file(exe.with_extension(e)));
    }
}

// ---------------------------------------------------------------- the status the settings page shows

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Idle,
    Checking,
    UpToDate,
    /// Found, and waiting for the person to choose to install.
    Available(String),
    Downloading(String),
    /// Installs by itself when the program closes, or from the scheduled task.
    InstallsOnClose(String),
    /// Already in place, for the next start.
    RestartToFinish(String),
    Failed(String),
}

enum Order {
    Check { auto: bool },
    Install,
}

#[derive(Default)]
struct Shared {
    status: Option<Status>,
    /// Stays set, for `run_pending_on_exit`: the installer and its signed hash.
    pending_installer: Option<(PathBuf, String)>,
    /// The person chose to install, so it goes on also with automatic updates off.
    chosen: bool,
}

impl Shared {
    /// An installer that came by itself waits, and automatic updates were turned off since.
    fn held(&self, auto: bool) -> bool {
        self.pending_installer.is_some() && !self.chosen && !auto
    }

    fn status(&self, auto: bool) -> Status {
        match &self.status {
            Some(Status::InstallsOnClose(v)) if self.held(auto) => Status::Available(v.clone()),
            s => s.clone().unwrap_or(Status::Idle),
        }
    }
}

pub struct Updater {
    shared: Arc<Mutex<Shared>>,
    orders: Sender<Order>,
    auto: Arc<std::sync::atomic::AtomicBool>,
    pub install: Install,
}

impl Updater {
    /// `auto` is read before each timed check, so turning it off stops the next one.
    pub fn start(ctx: eframe::egui::Context, auto: Arc<std::sync::atomic::AtomicBool>) -> Updater {
        let shared: Arc<Mutex<Shared>> = Arc::default();
        let install = detect();
        log::info!("update: running {CURRENT}, install type {install:?}");
        let (orders, inbox) = channel();
        let worker = Worker { shared: shared.clone(), install: install.clone(), ctx, manifest: None };
        let on = auto.clone();
        let _ = std::thread::Builder::new().name("updater".into()).spawn(move || {
            let mut worker = worker;
            let mut wait = FIRST_CHECK_AFTER;
            loop {
                match inbox.recv_timeout(wait) {
                    Ok(Order::Check { auto }) => worker.check(auto),
                    Ok(Order::Install) => worker.install_now(),
                    Err(RecvTimeoutError::Timeout) => {
                        wait = CHECK_EVERY;
                        if on.load(std::sync::atomic::Ordering::Relaxed) {
                            worker.check(true);
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        Updater { shared, orders, auto, install }
    }

    pub fn status(&self) -> Status {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner).status(self.auto.load(std::sync::atomic::Ordering::Relaxed))
    }

    /// Whether the person chose to install what's found, rather than it coming by itself.
    pub fn asked_for(&self) -> bool {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner).chosen
    }

    pub fn check_now(&self, auto: bool) {
        let _ = self.orders.send(Order::Check { auto });
    }

    pub fn install_now(&self) {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner).chosen = true;
        let _ = self.orders.send(Order::Install);
    }

    /// Starts a per-user installer once the window is gone, as it can't replace a running program.
    pub fn run_pending_on_exit(&self) {
        if !self.shared.lock().unwrap_or_else(PoisonError::into_inner).held(self.auto.load(std::sync::atomic::Ordering::Relaxed)) {
            install_pending(&self.shared);
        }
    }

    pub fn fail(&self, message: String) {
        log::warn!("update: {message}");
        self.shared.lock().unwrap_or_else(PoisonError::into_inner).status = Some(Status::Failed(message));
    }
}

/// Leaves the installing to a process of its own, as what's still running has to end first, this one included.
fn install_pending(shared: &Mutex<Shared>) {
    let pending = shared.lock().unwrap_or_else(PoisonError::into_inner).pending_installer.take();
    let Some((installer, hash)) = pending else { return };
    if crate::policy::current().no_updates {
        return log::info!("update: updates are managed by the administrator, so nothing is installed");
    }
    if let Err(e) = crate::fetch::start_apart(&[INSTALL_ONCE_CLOSED, &*installer.to_string_lossy(), &*hash]) {
        log::error!("update: couldn't start what installs it: {e}");
    }
}

const INSTALL_ONCE_CLOSED: &str = "--install-once-closed";

fn install_once_closed(installer: &Path, hash: &str) -> i32 {
    let install = detect();
    let Some(dir) = updates_dir(false).filter(|_| matches!(install, Install::PerUser { .. })) else { return 1 };
    // the installer can't replace a program that's running: the last window to close installs it
    if !all_closed(&dir, GONE_WITHIN, another_copy_running) {
        log::info!("update: another window is still open, so the update waits");
        return 0;
    }
    // It waited in a folder this person can write to since it was checked, so it's checked again right before it runs.
    if sha256_of(installer).as_deref() != Some(hash) {
        let _ = std::fs::remove_file(installer);
        log::error!("update: {} changed since it was checked, so it was deleted and not run", installer.display());
        return 1;
    }
    match run_installer(installer, &install).and_then(|mut c| c.spawn().map_err(|e| e.to_string())) {
        Ok(_) => {
            log::info!("update: installing {}", installer.display());
            0
        }
        Err(e) => {
            log::error!("update: couldn't start the installer: {e}");
            1
        }
    }
}

/// Whether a check found nothing beyond what's in place or waiting already, or couldn't find out. The task of a PC-wide
/// install does its own checks, so there's nothing to keep for that.
fn still_done(status: &Status, install: &Install, found: Option<&Manifest>) -> bool {
    matches!(status, Status::RestartToFinish(v) | Status::InstallsOnClose(v) if !matches!(install, Install::Machine { .. }) && found.is_none_or(|m| m.version == *v))
}

struct Worker {
    shared: Arc<Mutex<Shared>>,
    install: Install,
    ctx: eframe::egui::Context,
    manifest: Option<Manifest>,
}

impl Worker {
    fn set(&self, status: Status) {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner).status = Some(status);
        self.ctx.request_repaint();
    }

    fn fail(&self, message: String) {
        log::warn!("update: {message}");
        self.set(Status::Failed(message));
    }

    fn check(&mut self, auto: bool) {
        if crate::policy::current().no_updates {
            return self.set(Status::Idle);
        }
        let before = self.shared.lock().unwrap_or_else(PoisonError::into_inner).status.clone();
        self.set(Status::Checking);
        let Some(dir) = updates_dir(false) else { return self.fail(tr("There's no folder to download updates to").into()) };
        let _turn = take_turn(&dir);
        let found = fetch_manifest(&dir, false);
        if let Some(done) = before.filter(|s| still_done(s, &self.install, found.as_ref().ok())) {
            if let Err(e) = found {
                log::warn!("update: {e}");
            }
            return self.set(done);
        }
        match found {
            Err(e) => self.fail(e),
            Ok(manifest) if !is_newer(&manifest.version, CURRENT) => {
                log::info!("update: {CURRENT} is current, the newest release is {}", manifest.version);
                self.set(Status::UpToDate);
                clean_dir(&dir, None);
            }
            Ok(manifest) => {
                log::info!("update: {} is available", manifest.version);
                let version = manifest.version.clone();
                self.manifest = Some(manifest);
                match &self.install {
                    // the scheduled task does this without anyone here being asked
                    Install::Machine { .. } if machine_may_update(&crate::policy::current(), machine_switch()) => self.set(Status::InstallsOnClose(version)),
                    Install::Machine { .. } | Install::LinuxPackage(_) | Install::Unmanaged => self.set(Status::Available(version)),
                    _ if auto => self.put_in_place(&dir),
                    _ => self.set(Status::Available(version)),
                }
            }
        }
    }

    fn install_now(&mut self) {
        if crate::policy::current().no_updates {
            return self.set(Status::Idle);
        }
        let Some(dir) = updates_dir(false) else { return self.fail(tr("There's no folder to download updates to").into()) };
        let _turn = take_turn(&dir);
        self.put_in_place(&dir);
    }

    /// The part of `install_now` that `check` does too, in its own turn.
    fn put_in_place(&mut self, dir: &Path) {
        let Some(manifest) = self.manifest.take() else { return };
        let version = manifest.version.clone();
        self.set(Status::Downloading(version.clone()));
        let (path, hash) = match fetch_asset(&manifest, &self.install, dir, false) {
            Ok(found) => found,
            Err(e) => return self.fail(e),
        };
        clean_dir(dir, Some(&path));
        let result = match &self.install {
            Install::PerUser { .. } => {
                self.shared.lock().unwrap_or_else(PoisonError::into_inner).pending_installer = Some((path.clone(), hash));
                return self.set(Status::InstallsOnClose(version));
            }
            // another window may have done it, and Windows doesn't let it be done twice
            Install::Portable(target) | Install::AppImage(target) if sha256_of(target).as_deref() == Some(hash.as_str()) => Ok(()),
            Install::Portable(target) | Install::AppImage(target) => replace_file(target, &path),
            Install::MacApp(app) => replace_mac_app(app, &path),
            Install::LinuxPackage(packager) => install_linux_package(*packager, &path, &hash),
            Install::Machine { .. } | Install::Unmanaged => Err(tr("This copy can't update itself").to_string()),
        };
        match result {
            Ok(()) => {
                log::info!("update: {version} is in place");
                self.set(Status::RestartToFinish(version));
            }
            Err(e) => self.fail(trf!("Couldn't install the update: {error}", error = e)),
        }
    }
}

/// What runs as root: a copy of the package in a folder only root can write to, checked against the signed hash, is
/// what gets installed. The package itself sits in a folder this person can write to, for as long as the password
/// prompt is up and longer, so checking it here first wouldn't be enough.
const ROOT_INSTALL: &str = r#"set -eu
d=$(mktemp -d)
trap 'rm -rf "$d"' EXIT
f="$d/$(basename -- "$1")"
cp -- "$1" "$f"
echo "$2  $f" | sha256sum -c --quiet -
shift 2
"$@" "$f"
"#; // i18n-ignore: a shell script

/// `tool` with the checked copy of `package` after it, as root.
fn root_install(package: &Path, hash: &str, tool: &[&str]) -> Command {
    let mut c = Command::new("pkexec");
    c.args(["/bin/sh", "-c", ROOT_INSTALL, "sh"]).arg(package).arg(hash).args(tool);
    c
}

/// Asks for the password through the desktop's own dialog.
fn install_linux_package(packager: LinuxPackager, package: &Path, hash: &str) -> Result<(), String> {
    let tool: &[&str] = match packager {
        LinuxPackager::Apt => &["apt-get", "install", "-y"],
        LinuxPackager::Dnf => &["dnf", "install", "-y"],
        LinuxPackager::Zypper => &["zypper", "-n", "--no-gpg-checks", "in", "--allow-unsigned-rpm"],
        LinuxPackager::Pacman => &["pacman", "-U", "--noconfirm"],
    };
    let status = root_install(package, hash, tool).status().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(trf!("the package manager reported {status}", status = status))
    }
}

// ---------------------------------------------------------------- the scheduled task, and other command line runs

/// The settings page's switch for a machine install, as the task can't read anyone's settings: 0 or 1 in this file.
#[cfg(windows)]
fn machine_switch_file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("ProgramData")?).join(NAME).join("auto-update.txt")) // i18n-ignore: folder name
}

#[cfg(not(windows))]
fn machine_switch_file() -> Option<PathBuf> {
    None
}

/// What the switch says, if anyone has used it.
pub fn machine_switch() -> Option<bool> {
    let text = std::fs::read_to_string(machine_switch_file()?).ok()?;
    match text.trim() {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

/// Writing it needs no admin rights, but only the account that first wrote it, or an admin, can change it.
pub fn set_machine_switch(on: bool) -> Result<(), String> {
    let Some(file) = machine_switch_file() else { return Ok(()) };
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(&file, if on { "1" } else { "0" }).map_err(|_| tr("Another account set this for the whole PC. That account or an administrator can change it").to_string())
}

/// Whether the task installs updates: an administrator's policy, then the switch, then an administrator's default.
fn machine_may_update(policy: &crate::policy::Policy, switch: Option<bool>) -> bool {
    if policy.no_updates {
        return false;
    }
    if let Some(v) = policy.fixed_value("auto_update") {
        return v == "1";
    }
    switch.unwrap_or_else(|| policy.recommended_value("auto_update") != Some("0"))
}

#[cfg(windows)]
fn another_copy_running() -> bool {
    use daleris_integration::app::EXE;
    let output = hidden(&system_tool("tasklist")).args(["/FI", &format!("IMAGENAME eq {EXE}"), "/NH", "/FO", "CSV"]).output(); // i18n-ignore: tasklist's filter
    // this process is one of them
    output.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).matches(EXE).count() > 1)
}

#[cfg(not(windows))]
fn another_copy_running() -> bool {
    false
}

/// What the scheduled task runs. Nobody is watching, so it only logs.
fn run_service() -> i32 {
    let install = detect();
    log::info!("update service: running {CURRENT}, install type {install:?}");
    if !matches!(install, Install::Machine { .. }) {
        log::warn!("update service: this isn't a machine install");
        return 1;
    }
    if !machine_may_update(&crate::policy::current(), machine_switch()) {
        log::info!("update service: automatic updates are off");
        return 0;
    }
    let Some(dir) = updates_dir(true) else { return 1 };
    let manifest = match fetch_manifest(&dir, true) {
        Ok(m) => m,
        Err(e) => {
            log::warn!("update service: {e}");
            return 1;
        }
    };
    if !is_newer(&manifest.version, CURRENT) {
        clean_dir(&dir, None);
        return 0;
    }
    // first, so that nothing has to end for an update that can't be fetched
    let (path, _) = match fetch_asset(&manifest, &install, &dir, true) {
        Ok(found) => found,
        Err(e) => {
            log::warn!("update service: {e}");
            return 1;
        }
    };
    if !all_closed(&dir, GONE_WITHIN, another_copy_running) {
        log::info!("update service: {} is waiting for Daleris to close", manifest.version);
        return 0;
    }
    log::info!("update service: installing {}", manifest.version);
    // Not waiting for it, as this program is one of the files it replaces. It writes installer.log next to itself.
    match run_installer(&path, &install).and_then(|mut c| c.spawn().map_err(|e| e.to_string())) {
        Ok(_) => 0,
        Err(e) => {
            log::error!("update service: {e}");
            1
        }
    }
}

/// `--update-now`: everything the program does about an update, without a window, for scripts. A machine install
/// leaves the installing to the task, and asks for no rights it doesn't have.
fn run_now() -> i32 {
    if crate::policy::current().no_updates {
        println!("{}", tr("Updates are managed by the administrator"));
        return 0;
    }
    let install = detect();
    let shared: Arc<Mutex<Shared>> = Arc::default();
    let mut worker = Worker { shared: shared.clone(), install: install.clone(), ctx: eframe::egui::Context::default(), manifest: None };
    worker.check(true);
    if matches!(install, Install::LinuxPackage(_)) && worker.manifest.is_some() {
        worker.install_now();
    }
    let status = shared.lock().unwrap_or_else(PoisonError::into_inner).status.clone().unwrap_or(Status::Idle);
    println!("{status:?}");
    install_pending(&shared);
    i32::from(matches!(status, Status::Failed(_)))
}

/// Runs that do their job without a window. Returns the exit code if this was one.
pub fn handle_command_line() -> Option<i32> {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    match args.first().map(String::as_str) {
        Some("--version") => {
            println!("{NAME} {CURRENT}"); // i18n-ignore: the app's name and version, which scripts compare
            log::info!("--version: {CURRENT}");
            Some(0)
        }
        Some("--update-service") => Some(run_service()),
        Some("--update-now") => Some(run_now()),
        // what a window leaves behind when it closes, see `install_pending`
        Some(INSTALL_ONCE_CLOSED) => Some(install_once_closed(Path::new(args.get(1)?), args.get(2)?)),
        // for the update test: signs a list with the test build's published key
        #[cfg(feature = "update-test")]
        Some("--test-sign") => {
            use ed25519_dalek::Signer;
            let text = std::fs::read(args.get(1)?).ok()?;
            let signature = ed25519_dalek::SigningKey::from_bytes(&TEST_SEED).sign(&text);
            std::fs::write(args.get(2)?, signature.to_bytes()).ok()?;
            Some(0)
        }
        // for the release workflow: is this list signed by the key built into this program?
        Some("--verify-manifest") => {
            let read = |i: usize| args.get(i).and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
            match verified_manifest(&read(1), &read(2)) {
                Ok(m) => {
                    println!("{}", trn!(m.files.len(), "signature good: version {version}, {n} file", "signature good: version {version}, {n} files", version = m.version));
                    Some(0)
                }
                Err(e) => {
                    eprintln!("{e}");
                    Some(1)
                }
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 8032, section 7.1, test 2.
    const KEY: [u8; 32] = [
        0x3d, 0x40, 0x17, 0xc3, 0xe8, 0x43, 0x89, 0x5a, 0x92, 0xb7, 0x0a, 0xa7, 0x4d, 0x1b, 0x7e, 0xbc, 0x9c, 0x98, 0x2c, 0xcf, 0x2e, 0xc4, 0x96, 0x8c, 0xc0, 0xcd, 0x55, 0xf1, 0x2a, 0xf4, 0x66, 0x0c,
    ];
    const SIG: [u8; 64] = [
        0x92, 0xa0, 0x09, 0xa9, 0xf0, 0xd4, 0xca, 0xb8, 0x72, 0x0e, 0x82, 0x0b, 0x5f, 0x64, 0x25, 0x40, 0xa2, 0xb2, 0x7b, 0x54, 0x16, 0x50, 0x3f, 0x8f, 0xb3, 0x76, 0x22, 0x23, 0xeb, 0xdb, 0x69, 0xda, 0x08, 0x5a, 0xc1, 0xe4, 0x3e, 0x15, 0x99, 0x6e, 0x45, 0x8f, 0x36, 0x13, 0xd0, 0xf1, 0x1d, 0x8c, 0x38, 0x7b, 0x2e, 0xae, 0xb4, 0x30, 0x2a, 0xee, 0xb0, 0x0d, 0x29, 0x16, 0x12, 0xbb, 0x0c, 0x00,
    ];

    #[test]
    fn a_good_signature_passes_and_anything_changed_fails() {
        assert!(signature_ok(&KEY, &[0x72], &SIG));
        assert!(!signature_ok(&KEY, &[0x73], &SIG), "a changed message");
        let mut bad = SIG;
        bad[0] ^= 1;
        assert!(!signature_ok(&KEY, &[0x72], &bad), "a changed signature");
        assert!(!signature_ok(&KEY, &[0x72], &SIG[..63]), "a short signature");
        assert!(!signature_ok(&PUBLIC_KEY, &[0x72], &SIG), "another key");
    }

    #[test]
    fn the_real_key_is_a_valid_key() {
        assert!(VerifyingKey::from_bytes(&PUBLIC_KEY).is_ok());
        assert!(VerifyingKey::from_bytes(&BACKUP_PUBLIC_KEY).is_ok());
        assert!(VerifyingKey::from_bytes(&NIGHTLY_PUBLIC_KEY).is_ok());
        assert_ne!(PUBLIC_KEY, BACKUP_PUBLIC_KEY);
        assert_ne!(PUBLIC_KEY, NIGHTLY_PUBLIC_KEY);
    }

    #[cfg(not(feature = "update-test"))]
    #[test]
    fn a_release_and_a_nightly_build_dont_take_each_others_updates() {
        assert_eq!(trusted_keys().contains(&NIGHTLY_PUBLIC_KEY), NIGHTLY.is_some());
        assert_eq!(trusted_keys().contains(&PUBLIC_KEY), NIGHTLY.is_none());
    }

    #[test]
    fn a_later_nightly_build_is_newer() {
        assert!(is_newer("26.12.2903", "26.12.903"), "the 29th after the 9th");
        assert!(is_newer("27.1.103", "26.12.3103"), "a new year");
        assert!(is_newer("26.12.2915", "26.12.2903"), "a second one on a day");
    }

    #[cfg(not(feature = "update-test"))]
    #[test]
    fn the_real_program_refuses_the_test_builds_key() {
        use ed25519_dalek::Signer;
        let text = b"version 99.0.0\n";
        let signature = ed25519_dalek::SigningKey::from_bytes(&[7; 32]).sign(text);
        assert!(verified_manifest(text, &signature.to_bytes()).is_err());
    }

    #[test]
    fn administrators_decide_before_the_switch_and_the_switch_before_their_default() {
        use crate::policy::Policy;
        let may = machine_may_update;
        let fixed = |v: &str| Policy { fixed: vec![("auto_update", v.to_string())], ..Default::default() };
        let default = |v: &str| Policy { recommended: vec![("auto_update", v.to_string())], ..Default::default() };
        assert!(may(&Policy::default(), None), "on unless someone says otherwise");
        assert!(!may(&Policy::default(), Some(false)));
        assert!(may(&fixed("1"), Some(false)), "a fixed on beats the switch");
        assert!(!may(&fixed("0"), Some(true)), "a fixed off beats the switch");
        assert!(!may(&default("0"), None));
        assert!(may(&default("0"), Some(true)), "someone's choice beats a default");
        assert!(!may(&Policy { no_updates: true, ..fixed("1") }, Some(true)), "turned off altogether");
    }

    /// The script that runs as root, run here without pkexec: only a package that matches its hash reaches the tool.
    #[cfg(unix)]
    #[test]
    fn root_installs_only_the_checked_copy() {
        let dir = std::env::temp_dir().join(format!("daleris-root-install-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let package = dir.join("daleris-v9.9.9-linux-x64.deb");
        std::fs::write(&package, b"package").unwrap();
        let good = sha256_of(&package).unwrap();
        let run = |hash: &str| {
            let c = root_install(&package, hash, &["grep", "-q", "package"]);
            let args: Vec<_> = c.get_args().collect();
            Command::new(args[0]).args(&args[1..]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().unwrap().success()
        };
        assert!(run(&good), "the right hash installs");
        assert!(!run(&"0".repeat(64)), "a wrong hash doesn't");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn the_program_is_swapped_in_one_step() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("daleris-replace-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (target, new) = (dir.join("daleris"), dir.join("download"));
        std::fs::write(&target, b"old").unwrap();
        std::fs::write(&new, b"new").unwrap();
        // something running the old one keeps it
        let running = std::fs::File::open(&target).unwrap();
        replace_file(&target, &new).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        assert_eq!(std::fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(std::io::read_to_string(running).unwrap(), "old");
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left.len(), 2, "nothing left over: {left:?}");
        assert!(replace_file(&target, &dir.join("missing")).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"new", "a failed update leaves the program as it was");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn a_window_can_stay_open_for_two_updates() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("daleris-twice-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (target, new) = (dir.join("daleris.exe"), dir.join("download"));
        std::fs::write(&target, "1").unwrap();
        std::fs::write(&new, "2").unwrap();
        replace_file(&target, &new).unwrap();
        // like a running program's file: it can be read, but not deleted
        let running = std::fs::OpenOptions::new().read(true).share_mode(1).open(dir.join("daleris.old")).unwrap();
        std::fs::write(&new, "3").unwrap();
        replace_file(&target, &new).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"3");
        assert_eq!(std::io::read_to_string(running).unwrap(), "1");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What an AppImage starts has its variables too.
    #[cfg(unix)]
    #[test]
    fn another_programs_appimage_isnt_ours() {
        let dir = std::env::temp_dir().join(format!("daleris-appimage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("mount/usr/bin")).unwrap();
        std::os::unix::fs::symlink(dir.join("mount"), dir.join("link")).unwrap();
        let exe = std::fs::canonicalize(&dir).unwrap().join("mount/usr/bin/daleris");
        let of = |exe: &Path, dir: &Path| appimage_of(exe, dir, "/apps/x.AppImage".into());
        assert_eq!(of(&exe, &dir.join("mount")), Some("/apps/x.AppImage".into()));
        assert_eq!(of(&exe, &dir.join("link")), Some("/apps/x.AppImage".into()), "a link to the folder");
        assert_eq!(of(Path::new("/usr/bin/daleris"), &dir.join("mount")), None);
        assert_eq!(of(&exe, &dir.join("gone")), None);
        assert_eq!(of(&exe, Path::new("")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Runs itself under another name, puts something else in its place and starts "itself" again.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_program_that_was_replaced_starts_the_new_one() {
        if let Some(dir) = std::env::var_os("DALERIS_TEST_REPLACED").map(PathBuf::from) {
            replace_file(&dir.join("daleris"), &dir.join("new")).unwrap();
            return crate::fetch::start_apart(&[""; 0]).unwrap();
        }
        let me = std::env::current_exe().unwrap();
        // beside it, as a second name for a file has to be on the same disk
        let dir = me.with_file_name(format!("daleris-replaced-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::hard_link(&me, dir.join("daleris")).unwrap();
        std::fs::write(dir.join("new"), "#!/bin/sh\necho > \"$0.ran\"\n").unwrap();
        let ended = Command::new(dir.join("daleris")).args(["--exact", "update::tests::a_program_that_was_replaced_starts_the_new_one"]).env("DALERIS_TEST_REPLACED", &dir).output().unwrap();
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while !dir.join("daleris.ran").exists() && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        let ran = dir.join("daleris.ran").exists();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(ended.status.success() && ran, "{}", String::from_utf8_lossy(&ended.stdout));
    }

    #[test]
    fn one_window_at_a_time_and_its_lock_stays() {
        let dir = std::env::temp_dir().join(format!("daleris-turn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("daleris-v0.0.1-linux-x64"), "").unwrap();
        let turn = take_turn(&dir).unwrap();
        clean_dir(&dir, None);
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, [TURN]);
        let (tx, rx) = channel();
        let d = dir.clone();
        std::thread::spawn(move || tx.send(take_turn(&d).is_some()));
        assert_eq!(rx.recv_timeout(Duration::from_millis(200)), Err(RecvTimeoutError::Timeout), "the second one waits");
        drop(turn);
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn those_without_a_window_hear_that_an_update_waits() {
        let dir = std::env::temp_dir().join(format!("daleris-waits-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!update_waits(&dir));
        let asked = std::cell::Cell::new(0);
        let goes_when_asked = || {
            asked.set(asked.get() + 1);
            assert!(update_waits(&dir), "asked before anybody is waited for");
            assert!(!all_closed(&dir, Duration::ZERO, || false), "one at a time");
            asked.get() < 2
        };
        assert!(all_closed(&dir, Duration::from_secs(9), goes_when_asked));
        assert!(update_waits(&dir), "nobody comes back while it's installed");
        let note = std::fs::File::options().write(true).open(dir.join(WAITS)).unwrap();
        note.set_modified(std::time::SystemTime::now() - WAITS_FOR).unwrap();
        assert!(!update_waits(&dir), "one that never finished doesn't count for good");
        assert!(!all_closed(&dir, Duration::ZERO, || true));
        assert!(!update_waits(&dir), "a window stays open, so everybody else may too");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_check_leaves_alone_what_is_done() {
        let found = |v: &str| Manifest { version: v.into(), files: Vec::new() };
        let user = Install::PerUser { msi: true };
        for s in [Status::RestartToFinish("2.0.0".into()), Status::InstallsOnClose("2.0.0".into())] {
            assert!(still_done(&s, &user, Some(&found("2.0.0"))), "{s:?}");
            assert!(still_done(&s, &user, None), "no network, {s:?}");
            assert!(!still_done(&s, &user, Some(&found("2.0.1"))), "a newer one, {s:?}");
            assert!(!still_done(&s, &Install::Machine { msi: true }, None), "{s:?}");
        }
        assert!(!still_done(&Status::Available("2.0.0".into()), &user, None));
    }

    /// Runs itself with a server that isn't there and a folder of its own.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_check_without_a_network_keeps_what_is_done() {
        let dir = std::env::temp_dir().join(format!("daleris-offline-{}", std::process::id()));
        if std::env::var_os("DALERIS_TEST_UPDATE_URL").is_none() {
            let ran = Command::new(std::env::current_exe().unwrap()).args(["--exact", "update::tests::a_check_without_a_network_keeps_what_is_done"]).env("DALERIS_TEST_UPDATE_URL", "http://127.0.0.1:9").env("XDG_STATE_HOME", &dir).output().unwrap();
            let _ = std::fs::remove_dir_all(&dir);
            return assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stdout));
        }
        for (before, after) in [(Status::RestartToFinish("99.0.0".into()), true), (Status::Available("99.0.0".into()), false)] {
            let shared = Arc::new(Mutex::new(Shared { status: Some(before.clone()), ..Default::default() }));
            Worker { shared: shared.clone(), install: Install::Unmanaged, ctx: Default::default(), manifest: None }.check(true);
            assert_eq!(shared.lock().unwrap().status == Some(before), after);
        }
    }

    #[test]
    fn turned_off_an_installer_waits_for_the_person() {
        let mut s = Shared { status: Some(Status::InstallsOnClose("2.0.0".into())), pending_installer: Some(("x".into(), String::new())), chosen: false };
        assert_eq!((s.held(true), s.status(true)), (false, Status::InstallsOnClose("2.0.0".into())));
        assert_eq!((s.held(false), s.status(false)), (true, Status::Available("2.0.0".into())));
        s.chosen = true;
        assert_eq!((s.held(false), s.status(false)), (false, Status::InstallsOnClose("2.0.0".into())));
        // a PC-wide install has a switch of its own
        s = Shared { status: s.status, ..Default::default() };
        assert_eq!(s.status(false), Status::InstallsOnClose("2.0.0".into()));
    }

    #[test]
    fn unsigned_lists_are_refused() {
        assert!(verified_manifest(b"version 99.0.0\n", &[0; 64]).is_err());
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(is_newer("0.0.10", "0.0.9"));
        assert!(is_newer("0.1.0", "0.0.99"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(is_newer("v0.0.2", "0.0.1"));
        assert!(!is_newer("0.0.1", "0.0.1"), "the same version");
        assert!(!is_newer("0.0.1", "0.0.2"), "older");
        assert!(!is_newer("nonsense", "0.0.1"));
        assert!(!is_newer("1.2", "0.0.1"));
    }

    #[test]
    fn lists_are_read_and_rubbish_is_refused() {
        let m = parse_manifest("version 1.2.3\nfile ABC123 daleris-v1.2.3-windows-x64.msi\nfile def456 name with spaces.zip\n").expect("reads");
        assert_eq!(m.version, "1.2.3");
        assert_eq!(m.files[0], ("daleris-v1.2.3-windows-x64.msi".to_string(), "abc123".to_string()));
        assert_eq!(m.files[1].0, "name with spaces.zip");
        assert!(parse_manifest("file abc name\n").is_none(), "no version");
        assert!(parse_manifest("version soon\n").is_none(), "a version that isn't one");
    }
}
