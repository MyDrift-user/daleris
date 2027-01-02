//! Magnet links and .torrent files opened with Daleris: telling the system so, for this person only and only while they
//! want it, and handing what a second start brings to a window that's there.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::download::{list_dir, new_id, write};
use crate::util::{esc, unesc};

/// On a Mac a link comes as an event to a running app, which the window's library doesn't pass on.
pub const WORKS: bool = cfg!(any(windows, target_os = "linux"));

// ---------------------------------------------------------------- the system

#[cfg(windows)]
mod imp {
    use daleris_integration::reg::Hive;
    use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};

    use daleris_integration::{app::NAME, by_build};

    const LINK_ID: &str = by_build!("Daleris.magnet", "DalerisNightly.magnet"); // i18n-ignore: names in the registry
    const FILE_ID: &str = by_build!("Daleris.torrent", "DalerisNightly.torrent"); // i18n-ignore: names in the registry
    const LINK: &str = by_build!(r"Software\Classes\Daleris.magnet", r"Software\Classes\DalerisNightly.magnet");
    const FILE: &str = by_build!(r"Software\Classes\Daleris.torrent", r"Software\Classes\DalerisNightly.torrent");
    const MAGNET: &str = r"Software\Classes\magnet";
    const ENDING: &str = r"Software\Classes\.torrent";
    const OWN: &str = by_build!(r"Software\Daleris", r"Software\Daleris Nightly");
    const ABOUT: &str = by_build!(r"Software\Daleris\Capabilities", r"Software\Daleris Nightly\Capabilities");
    const APPS: &str = r"Software\RegisteredApplications";
    const COMMAND: &str = r"shell\open\command";

    /// Whether a command there is this one, also of a copy that has moved since.
    fn ours(command: &str) -> bool {
        command.to_ascii_lowercase().contains("daleris") && command.to_ascii_lowercase().contains("nightly") == daleris_integration::app::NIGHTLY.is_some() && command.contains(" --torrent ")
    }

    /// What Windows needs to offer Daleris for these. Which program the person chose for them Windows keeps to itself,
    /// and what another one has registered stays.
    pub fn set(on: bool) -> Result<(), String> {
        apply(&Hive::real(), &crate::browser::program().ok_or("no path")?, on)?; // i18n-ignore: names in the registry and for the desktop
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
        Ok(())
    }

    pub fn apply(h: &Hive, exe: &str, on: bool) -> Result<(), String> {
        let magnet = h.read_text(&format!(r"{MAGNET}\{COMMAND}"), "");
        let ending = h.read_text(ENDING, "");
        if !on {
            if magnet.is_some_and(|c| ours(&c)) {
                h.delete_tree(MAGNET);
            }
            if ending.as_deref() == Some(FILE_ID) { // i18n-ignore: names in the registry and for the desktop
                h.delete_value(ENDING, "");
            }
            h.delete_value(&format!(r"{ENDING}\OpenWithProgids"), FILE_ID); // i18n-ignore: names in the registry and for the desktop
            h.delete_value(APPS, NAME); // i18n-ignore: names in the registry and for the desktop
            [LINK, FILE, ABOUT].iter().for_each(|k| h.delete_tree(k));
            for k in [&format!(r"{ENDING}\OpenWithProgids"), ENDING, OWN] {
                h.delete_if_empty(k);
            }
            return Ok(());
        }
        let command = format!("\"{exe}\" --torrent \"%1\"");
        let mut all = vec![
            (LINK.to_string(), "", "Magnet link".to_string()), // i18n-ignore: what Windows calls the kind of link
            (LINK.to_string(), "URL Protocol", String::new()), // i18n-ignore: a registry value's name
            (format!(r"{LINK}\DefaultIcon"), "", format!("{exe},0")),
            (format!(r"{LINK}\{COMMAND}"), "", command.clone()),
            (FILE.to_string(), "", "Torrent".to_string()), // i18n-ignore: what Windows calls the kind of file
            (format!(r"{FILE}\DefaultIcon"), "", format!("{exe},0")),
            (format!(r"{FILE}\{COMMAND}"), "", command.clone()),
            (format!(r"{ENDING}\OpenWithProgids"), FILE_ID, String::new()), // i18n-ignore: names in the registry and for the desktop
            (ABOUT.to_string(), "ApplicationName", NAME.to_string()), // i18n-ignore: names in the registry and for the desktop
            (ABOUT.to_string(), "ApplicationDescription", NAME.to_string()), // i18n-ignore: names in the registry and for the desktop
            (format!(r"{ABOUT}\UrlAssociations"), "magnet", LINK_ID.to_string()), // i18n-ignore: names in the registry and for the desktop
            (format!(r"{ABOUT}\FileAssociations"), ".torrent", FILE_ID.to_string()), // i18n-ignore: names in the registry and for the desktop
            (APPS.to_string(), NAME, ABOUT.to_string()), // i18n-ignore: names in the registry and for the desktop
        ];
        if magnet.is_none_or(|c| ours(&c)) {
            all.push((MAGNET.to_string(), "", "URL:magnet".to_string()));
            all.push((MAGNET.to_string(), "URL Protocol", String::new())); // i18n-ignore: a registry value's name
            all.push((format!(r"{MAGNET}\{COMMAND}"), "", command));
        }
        if ending.is_none_or(|p| p.is_empty() || p == FILE_ID) { // i18n-ignore: names in the registry and for the desktop
            all.push((ENDING.to_string(), "", FILE_ID.to_string())); // i18n-ignore: names in the registry and for the desktop
        }
        match all.iter().find(|(k, n, v)| !h.write_text(k, n, v)) {
            Some((k, ..)) => Err(trf!("Couldn't write {file}: {error}", file = k, error = std::io::Error::last_os_error())),
            None => Ok(()),
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    const NAME: &str = daleris_integration::by_build!("daleris-torrents.desktop", "daleris-nightly-torrents.desktop");
    const TYPES: [&str; 2] = ["x-scheme-handler/magnet", "application/x-bittorrent"];
    /// what had them before, one for each type
    const BEFORE: &str = "X-Daleris-Before=";

    fn dir(var: &str, usual: &str) -> Option<PathBuf> {
        std::env::var_os(var).map(PathBuf::from).filter(|d| d.is_absolute()).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(usual)))
    }

    fn ask(args: &[&str]) -> Result<String, String> {
        let out = Command::new("xdg-mime").args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().map_err(|e| format!("xdg-mime: {e}"))?;
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// A file for the desktop that names Daleris for the two, of the person's own, beside the one it's installed with.
    pub fn set(on: bool) -> Result<(), String> {
        let bad = "no home folder"; // i18n-ignore: there always is one
        let file = dir("XDG_DATA_HOME", ".local/share").ok_or(bad)?.join("applications").join(NAME); // i18n-ignore: a folder's name
        let there = std::fs::read_to_string(&file).ok();
        let before = there.as_deref().and_then(|t| t.lines().find_map(|l| l.strip_prefix(BEFORE))).map(str::to_string);
        if !on {
            let Some(before) = before else { return Ok(()) };
            for (t, was) in TYPES.iter().zip(before.split(';')) {
                if ask(&["query", "default", t]).is_ok_and(|now| now == NAME) && !was.is_empty() {
                    let _ = ask(&["default", was, t]);
                }
            }
            std::fs::remove_file(&file).map_err(|e| e.to_string())?;
            return forget(&dir("XDG_CONFIG_HOME", ".config").ok_or(bad)?.join("mimeapps.list")).map_err(|e| e.to_string()); // i18n-ignore: a file's name
        }
        let new = before.is_none();
        let before = match before {
            Some(b) => b,
            None => TYPES.iter().map(|t| ask(&["query", "default", t])).collect::<Result<Vec<_>, _>>()?.join(";"),
        };
        let text = entry(&crate::browser::program().ok_or(bad)?, &before);
        if there.as_deref() != Some(text.as_str()) {
            let write = |d: &Path| std::fs::create_dir_all(d).and_then(|()| std::fs::write(&file, &text));
            file.parent().map_or(Ok(()), write).map_err(|e| trf!("Couldn't write {file}: {error}", file = file.display(), error = e))?;
        }
        // once: somebody who chose another program since then keeps it
        if new {
            for t in TYPES {
                ask(&["default", NAME, t])?;
            }
        }
        Ok(())
    }

    pub fn entry(exe: &str, before: &str) -> String {
        let quoted: String = exe.chars().flat_map(|c| match c {
            '"' | '\\' | '`' | '$' => vec!['\\', c],
            '%' => vec!['%', '%'],
            c => vec![c],
        }).collect();
        // a file for the desktop reads a backslash once more itself
        let quoted = quoted.replace('\\', "\\\\");
        format!("[Desktop Entry]\nType=Application\nName={}\nIcon={}\nExec=\"{quoted}\" --torrent %u\nMimeType={};\nNoDisplay=true\nTerminal=false\n{BEFORE}{before}\n", daleris_integration::app::NAME, daleris_integration::app::ID, TYPES.join(";")) // i18n-ignore: a file for the desktop
    }

    /// Takes the name out of the person's list of which program opens what, where it would lead to nothing.
    pub fn forget(list: &Path) -> std::io::Result<()> {
        let Ok(text) = std::fs::read_to_string(list) else { return Ok(()) };
        let new: String = text
            .lines()
            .filter_map(|l| match l.split_once('=') {
                Some((t, v)) if TYPES.contains(&t) => {
                    let left: Vec<&str> = v.split(';').filter(|p| !p.is_empty() && *p != NAME).collect();
                    (!left.is_empty()).then(|| format!("{t}={}\n", left.join(";")))
                }
                _ => Some(format!("{l}\n")),
            })
            .collect();
        if new == text { Ok(()) } else { std::fs::write(list, new) }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    pub fn set(_: bool) -> Result<(), String> {
        Ok(())
    }
}

/// Makes the system open them with Daleris, or takes that back. The same again changes nothing but the path of a
/// program that was moved. Not for the window's own thread.
pub fn set(on: bool) -> Result<(), String> {
    #[cfg(windows)]
    if crate::integration::is_elevated() {
        return Ok(());
    }
    imp::set(on)
}

// ---------------------------------------------------------------- from a second start to a window

/// What's handed over.
#[derive(Debug, Clone, PartialEq)]
pub enum Offer {
    /// a magnet link or the path of a .torrent file
    Torrent(String),
    /// the address of a repository a website has a button for
    Clone(String),
    /// a folder of a repository, or an item in one to be shown there, and what was looked for when it isn't there
    Show(PathBuf, Option<crate::git::Gone>),
    /// a server of repositories, and what runs on it
    Server(String, String),
}

impl Offer {
    /// In a line. The words before a tab can't come from what's escaped, so nothing given to `--torrent` is taken for
    /// another kind.
    pub fn line(&self) -> String {
        let e = |s: &str| esc(Path::new(s));
        match self {
            Offer::Torrent(t) => e(t),
            Offer::Clone(url) => format!("clone\t{}", e(url)),
            Offer::Show(p, None) => format!("show\t{}", esc(p)),
            Offer::Show(p, Some(g)) => format!("show\t{}\t{}\t{}\t{}", esc(p), e(&g.path), e(&g.wanted), e(&g.here)),
            Offer::Server(host, kind) => format!("server\t{}\t{}", e(host), e(kind)),
        }
    }

    pub fn read(line: &str) -> Option<Offer> {
        let text = |s: &str| unesc(s).to_string_lossy().into_owned();
        Some(match line.split('\t').collect::<Vec<_>>()[..] {
            [t] => Offer::Torrent(text(t)),
            ["clone", url] => Offer::Clone(text(url)),
            ["show", p] => Offer::Show(unesc(p), None),
            ["show", p, path, wanted, here] => Offer::Show(unesc(p), Some(crate::git::Gone { path: text(path), wanted: text(wanted), here: text(here) })),
            ["server", host, kind] => Offer::Server(text(host), text(kind)),
            _ => return None,
        })
    }
}

/// Gives it to a window that's there, or starts one for it. Several at the same moment wait for each other, so that they
/// all come to the same window.
pub fn deliver(what: Offer) -> std::io::Result<()> {
    let all = [what];
    let starting = list_dir().and_then(|d| {
        std::fs::create_dir_all(&d).ok()?;
        std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(d.join("starting")).ok()
    });
    let until = Instant::now() + Duration::from_secs(10);
    while starting.as_ref().is_some_and(|f| f.try_lock().is_err()) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    if hand_over(&all) {
        return Ok(());
    }
    // somebody just clicked something for it, so on Windows it comes to the front, see `ready::FRONT_ON_START`
    crate::fetch::start_apart(&[if cfg!(windows) { "--front" } else { "--new-window" }, "--offer", &*all[0].line()])?;
    let until = Instant::now() + Duration::from_secs(8);
    while Instant::now() < until && !a_window_is_there() {
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// Held by every window that takes them, for as long as it's there.
pub fn takes() -> Option<std::fs::File> {
    let f = lock()?;
    f.lock_shared().ok().map(|()| f)
}

fn lock() -> Option<std::fs::File> {
    let d = list_dir()?;
    std::fs::create_dir_all(&d).ok()?;
    std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(d.join("windows")).ok()
}

/// Whether somebody holds it.
pub fn a_window_is_there() -> bool {
    lock().is_some_and(|f| matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)))
}

/// Hands what this start was given to a window that's there. Whether one took it.
pub fn hand_over(what: &[Offer]) -> bool {
    if !a_window_is_there() {
        return false;
    }
    let Some(file) = list_dir().map(|d| d.join(format!("{}.offer", new_id()))) else { return false };
    #[cfg(windows)]
    unsafe {
        // the one that takes it comes to the front, which this start may allow it as the person just clicked something
        let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(windows::Win32::UI::WindowsAndMessaging::ASFW_ANY);
    }
    let text: String = what.iter().map(|w| w.line() + "\n").collect();
    if write(&file, text).is_err() {
        return false;
    }
    let until = Instant::now() + Duration::from_secs(4);
    while Instant::now() < until {
        if !file.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // taken at the last moment, or not at all
    std::fs::remove_file(&file).is_err()
}

/// What other starts brought. Of several windows only one gets it.
pub fn handed() -> Vec<Offer> {
    let files = list_dir().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten().map(|e| e.path());
    files
        .filter(|p| p.extension().is_some_and(|e| e == "offer"))
        .filter_map(|p| {
            let mine = p.with_extension("taken");
            std::fs::rename(&p, &mine).ok()?;
            let text = std::fs::read_to_string(&mine).ok();
            let _ = std::fs::remove_file(&mine);
            text
        })
        .flat_map(|t| t.lines().filter_map(Offer::read).collect::<Vec<_>>())
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn what_is_handed_over_stays_what_it_is() {
        use super::Offer;
        for o in [Offer::Torrent("clone\thttps://x/y".into()), Offer::Torrent("magnet:?a|b%".into()), Offer::Clone("https://x/y\nz".into()), Offer::Show("/srv/a\tb \u{e4}".into(), None), Offer::Show("/srv".into(), Some(crate::git::Gone { path: "a\tb".into(), wanted: String::new(), here: "main".into() })), Offer::Server("a".into(), "forgejo".into())] {
            assert_eq!(Offer::read(&o.line()), Some(o));
        }
        assert_eq!(Offer::read("erase\t/srv"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_desktop_gets_a_file_and_the_list_loses_only_our_name() {
        let e = super::imp::entry("/opt/my \"apps\"/100%/daleris", ";transmission.desktop");
        assert!(e.contains("\nExec=\"/opt/my \\\\\"apps\\\\\"/100%%/daleris\" --torrent %u\n"), "{e}");
        assert!(e.contains("\nMimeType=x-scheme-handler/magnet;application/x-bittorrent;\n"));
        let f = std::env::temp_dir().join(format!("daleris-mimeapps-{}", std::process::id()));
        let ours = daleris_integration::by_build!("daleris-torrents.desktop", "daleris-nightly-torrents.desktop");
        std::fs::write(&f, format!("[Default Applications]\ntext/plain=a.desktop\nx-scheme-handler/magnet={ours}\n[Added Associations]\napplication/x-bittorrent={ours};b.desktop;\n")).unwrap();
        super::imp::forget(&f).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "[Default Applications]\ntext/plain=a.desktop\n[Added Associations]\napplication/x-bittorrent=b.desktop\n");
        let _ = std::fs::remove_file(f);
    }

    #[cfg(windows)]
    #[test]
    fn the_registry_is_as_before_afterwards() {
        use daleris_integration::reg::Hive;
        let key = format!(r"Software\DalerisTest-{}-links", std::process::id());
        let h = Hive::below(&key);
        let exe = r"C:\Program Files\Daleris\daleris.exe";
        super::imp::apply(&h, exe, true).unwrap();
        assert_eq!(h.read_text(r"Software\Classes\magnet\shell\open\command", "").as_deref(), Some("\"C:\\Program Files\\Daleris\\daleris.exe\" --torrent \"%1\""));
        super::imp::apply(&h, exe, false).unwrap();
        for k in [r"Software\Classes\magnet", r"Software\Classes\.torrent", r"Software\Classes\Daleris.torrent", r"Software\Daleris"] {
            assert!(!h.key_exists(k), "{k}");
        }
        // another program's stays, on the way there and back
        h.write_text(r"Software\Classes\magnet\shell\open\command", "", "other.exe %1");
        h.write_text(r"Software\Classes\.torrent", "", "Other");
        super::imp::apply(&h, exe, true).unwrap();
        super::imp::apply(&h, exe, false).unwrap();
        assert_eq!(h.read_text(r"Software\Classes\magnet\shell\open\command", "").as_deref(), Some("other.exe %1"));
        assert_eq!(h.read_text(r"Software\Classes\.torrent", "").as_deref(), Some("Other"));
        Hive::real().delete_tree(&key);
    }
}
