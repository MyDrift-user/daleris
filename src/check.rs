//! Files that aren't trusted yet: Microsoft Defender looks at them, and Windows Sandbox opens them where they can do no
//! harm. Both belong to Windows.

use std::path::{Path, PathBuf};

/// What Defender says about a file.
#[derive(Debug, PartialEq)]
pub enum Found {
    Nothing,
    /// by the name it has for it, which may be empty
    Threat(String),
    /// it couldn't look, and why in its own words
    Unchecked(String),
}

/// Whether there's a sandbox to open something in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sandbox {
    Ready,
    /// one of Windows's features that isn't switched on
    Off,
    /// Windows Home hasn't got it, and no other system
    Never,
}

/// How long a large file may take. It's let through then, as not looked at.
#[cfg(windows)]
const LONGEST: std::time::Duration = std::time::Duration::from_secs(600);

/// How Defender's program ended, from its exit code and what it wrote. Its code alone says nothing: it's 0 as well for a
/// file it was told to skip, and for a threat it has put away.
#[cfg_attr(not(windows), allow(dead_code))]
fn read(code: Option<i32>, said: &str) -> Found {
    let value = |l: &str| l.split_once(':').map(|(k, v)| (k.trim().to_string(), v.trim().to_string()));
    if let Some((_, name)) = said.lines().filter_map(value).find(|(k, _)| k == "Threat") { // i18n-ignore: what it writes
        return Found::Threat(name);
    }
    if code == Some(0) && said.contains("found no threats") { // i18n-ignore: what it writes
        return Found::Nothing;
    }
    if said.lines().any(|l| l.contains(" found ") && l.contains(" threats")) { // i18n-ignore: what it writes
        return Found::Threat(String::new());
    }
    let why = said.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or_default();
    Found::Unchecked(why.to_string())
}

/// Has Defender look at a file or a folder. Takes as long as that takes.
#[cfg(windows)]
pub fn defender(path: &Path) -> Found {
    use std::io::Read;
    use std::process::Stdio;
    let Some(tool) = tool() else { return Found::Unchecked(String::new()) };
    let started = crate::update::hidden(tool).args(["-Scan", "-ScanType", "3", "-DisableRemediation", "-File"]).arg(path).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    let mut kid = match started {
        Ok(k) => k,
        Err(e) => return Found::Unchecked(e.to_string()),
    };
    let out = kid.stdout.take();
    let said = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = out.map(|o| o.take(1 << 20).read_to_end(&mut b));
        String::from_utf8_lossy(&b).into_owned()
    });
    let since = std::time::Instant::now();
    let code = loop {
        match kid.try_wait() {
            Ok(Some(s)) => break s.code(),
            Ok(None) if since.elapsed() < LONGEST => std::thread::sleep(std::time::Duration::from_millis(100)),
            _ => {
                let _ = kid.kill();
                let _ = kid.wait();
                break None;
            }
        }
    };
    let found = read(code, &said.join().unwrap_or_default());
    log::info!("Defender looked for {} ms: {}", since.elapsed().as_millis(), match &found { Found::Nothing => "nothing", Found::Threat(n) => n, Found::Unchecked(w) => w });
    found
}

#[cfg(not(windows))]
pub fn defender(_: &Path) -> Found {
    Found::Unchecked(String::new())
}

/// Defender's program for the command line: the one that came with its last update, or Windows's own.
#[cfg(windows)]
fn tool() -> Option<PathBuf> {
    let dir = |var: &str, p: &str| std::env::var_os(var).map(|d| PathBuf::from(d).join(p));
    let number = |p: &Path| p.file_name().map(|n| n.to_string_lossy().split(['.', '-']).filter_map(|n| n.parse::<u64>().ok()).collect::<Vec<_>>()).unwrap_or_default();
    let mut all: Vec<PathBuf> = dir("ProgramData", r"Microsoft\Windows Defender\Platform").and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten().map(|e| e.path()).collect(); // i18n-ignore: folder names
    all.sort_by_key(|p| std::cmp::Reverse(number(p)));
    all.extend(dir("ProgramFiles", "Windows Defender")); // i18n-ignore: folder names
    all.into_iter().map(|d| d.join("MpCmdRun.exe")).find(|f| f.is_file())
}

#[cfg(windows)]
fn program() -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join(r"System32\WindowsSandbox.exe")
}

/// It takes a restart of Windows to change, so it's looked up once.
#[cfg(windows)]
pub fn sandbox() -> Sandbox {
    static IS: std::sync::OnceLock<Sandbox> = std::sync::OnceLock::new();
    *IS.get_or_init(|| {
        let edition = crate::fsx::reg_text(windows::Win32::System::Registry::HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "EditionID").unwrap_or_default();
        if program().is_file() {
            Sandbox::Ready
        } else if edition.starts_with("Core") { // i18n-ignore: what Windows calls its Home editions
            Sandbox::Never
        } else {
            Sandbox::Off
        }
    })
}

#[cfg(not(windows))]
pub fn sandbox() -> Sandbox {
    Sandbox::Never
}

/// What Windows is told about it: what's in `from` can be read and nothing else of this PC.
#[cfg_attr(not(windows), allow(dead_code))]
fn plan(from: &[(PathBuf, String)], network: bool) -> String {
    let safe = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let desk = r"C:\Users\WDAGUtilityAccount\Desktop";
    let folders: String = from
        .iter()
        .map(|(p, name)| format!("<MappedFolder><HostFolder>{}</HostFolder><SandboxFolder>{desk}\\{}</SandboxFolder><ReadOnly>true</ReadOnly></MappedFolder>", safe(&p.to_string_lossy()), safe(name)))
        .collect();
    let first = from.first().map(|f| safe(&f.1)).unwrap_or_default();
    format!(
        "<Configuration><VGpu>Disable</VGpu><Networking>{}</Networking><AudioInput>Disable</AudioInput><VideoInput>Disable</VideoInput><PrinterRedirection>Disable</PrinterRedirection><ClipboardRedirection>Disable</ClipboardRedirection><ProtectedClient>Enable</ProtectedClient><MappedFolders>{folders}</MappedFolders><LogonCommand><Command>explorer.exe \"{desk}\\{first}\"</Command></LogonCommand></Configuration>",
        if network { "Enable" } else { "Disable" } // i18n-ignore: what Windows reads
    )
}

/// Opens Windows Sandbox with these files and folders in it, and nothing else of this PC. Touches the disk.
#[cfg(windows)]
pub fn open_in_sandbox(paths: &[PathBuf], network: bool) -> std::io::Result<()> {
    let base = crate::util::log_dir().ok_or(std::io::ErrorKind::NotFound)?.join("sandbox");
    // there's only ever one sandbox, so what an earlier one was given is done with
    let _ = std::fs::remove_dir_all(&base);
    let desk = base.join(format!("{}", crate::history::now()));
    let files = desk.join("files");
    std::fs::create_dir_all(&files)?;
    let mut all = Vec::new();
    for p in paths {
        let Some(name) = p.file_name() else { continue };
        if p.is_dir() {
            all.push((p.clone(), name.to_string_lossy().into_owned()));
            continue;
        }
        // only the file, not the folder it's in. A second name for it takes no room, where the drive can do that
        let to = files.join(name);
        std::fs::hard_link(p, &to).or_else(|_| std::fs::copy(p, &to).map(drop))?;
    }
    if all.len() < paths.len() {
        all.insert(0, (files, "Check".to_string())); // i18n-ignore: a folder in the sandbox
    }
    let file = desk.join("check.wsb");
    std::fs::write(&file, plan(&all, network))?;
    std::process::Command::new(program()).arg(&file).spawn().map(crate::bg::let_go)
}

#[cfg(not(windows))]
pub fn open_in_sandbox(_: &[PathBuf], _: bool) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// Switches the feature on, for which Windows asks an administrator. It's there after a restart.
#[cfg(windows)]
pub fn switch_sandbox_on() -> Result<(), String> {
    crate::shell::run_elevated("dism.exe", "/online /enable-feature /featurename:Containers-DisposableClientVM /all /norestart /quiet").and_then(|code| match code { // i18n-ignore: a command line
        // the second is for one that wants a restart
        0 | 3010 => Ok(()),
        c => Err(format!("DISM: {c:#x}")), // i18n-ignore: a tool's name
    })
}

#[cfg(not(windows))]
pub fn switch_sandbox_on() -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_defender_writes_is_understood() {
        assert_eq!(read(Some(0), "Scan starting...\r\nScan finished.\r\nScanning C:\\a found no threats.\r\n"), Found::Nothing);
        let bad = "Scan starting...\r\nScan finished.\r\nScanning C:\\a found 1 threats.\r\n\r\n<====LIST OF DETECTED THREATS====>\r\n---- Threat information ----\r\nThreat                  : Virus:DOS/EICAR_Test_File\r\nResources               : 1 total\r\n    file                : C:\\a\r\n";
        assert_eq!(read(Some(2), bad), Found::Threat("Virus:DOS/EICAR_Test_File".into()));
        assert_eq!(read(Some(2), "CmdTool: Failed with hr = 0x800106BA. Check C:\\x.log for more information\r\n\r\n"), Found::Unchecked("CmdTool: Failed with hr = 0x800106BA. Check C:\\x.log for more information".into()));
        assert_eq!(read(None, ""), Found::Unchecked(String::new()));
        assert_eq!(read(Some(0), "Scan finished.\r\nScanning C:\\a was skipped.\r\n"), Found::Unchecked("Scanning C:\\a was skipped.".into()));
        assert_eq!(read(Some(0), "Scan finished.\r\nScanning C:\\a found 1 threats.\r\n"), Found::Threat(String::new()));
    }

    #[test]
    fn the_sandbox_is_shut_off_from_the_rest() {
        let p = plan(&[("C:\\a & b".into(), "Check".into())], false);
        assert!(p.contains("<HostFolder>C:\\a &amp; b</HostFolder>") && p.contains("<Networking>Disable</Networking>") && p.contains("<ClipboardRedirection>Disable</ClipboardRedirection>"), "{p}");
        assert!(!p.contains("<ReadOnly>false") && p.matches("<ReadOnly>true").count() == 1);
        assert!(plan(&[], true).contains("<Networking>Enable</Networking>"));
    }
}
