use std::cmp::Ordering;
#[cfg(windows)]
use std::ffi::OsStr;
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

#[cfg(any(windows, target_os = "macos"))]
use daleris_integration::app::NAME;
#[cfg(not(any(windows, target_os = "macos")))]
use daleris_integration::app::ID;

/// A folder from the environment, ignored when empty or relative as the XDG rules ask.
#[cfg(not(windows))]
fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute())
}

/// Where the settings file and icon packs live:
/// `%APPDATA%\Daleris`, `~/Library/Application Support/Daleris` or `~/.config/daleris`, or those of the nightly build.
pub fn config_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    return std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(NAME)); // i18n-ignore: folder name
    #[cfg(target_os = "macos")]
    return env_dir("HOME").map(|h| h.join("Library/Application Support").join(NAME)); // i18n-ignore: folder name
    #[cfg(not(any(windows, target_os = "macos")))]
    return env_dir("XDG_CONFIG_HOME").or_else(|| env_dir("HOME").map(|h| h.join(".config"))).map(|d| d.join(ID));
}

/// Is this the top of the drive the system runs from?
pub fn is_system_root(path: &std::path::Path) -> bool {
    #[cfg(windows)]
    {
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        path.to_str().is_some_and(|p| p.trim_end_matches('\\').eq_ignore_ascii_case(&drive))
    }
    #[cfg(not(windows))]
    {
        path == std::path::Path::new("/")
    }
}

/// Brings along the settings from when the app was called Bolt Explorer. Only Windows saved any then.
pub fn adopt_old_settings() {
    #[cfg(windows)]
    if let Some(new) = config_dir().filter(|d| !d.exists() && daleris_integration::app::NIGHTLY.is_none()) {
        if let Some(old) = new.parent().map(|p| p.join("BoltExplorer")).filter(|d| d.is_dir()) {
            let _ = std::fs::rename(old, new);
        }
    }
}

/// `name.txt` with something added before its end, as in `name.txt.bak`.
fn beside(path: &std::path::Path, end: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(end);
    path.with_file_name(name)
}

/// Is this what a settings file holds? A crash or power cut can leave one empty or full of zeros.
fn sound(bytes: &[u8]) -> bool {
    !bytes.iter().all(u8::is_ascii_whitespace) && !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok()
}

/// The text of a file, if it's there and reads well.
pub fn sound_text(path: &std::path::Path) -> Option<String> {
    std::fs::read(path).ok().filter(|b| sound(b)).and_then(|b| String::from_utf8(b).ok())
}

/// Writes a file so a crash or power cut leaves the old one or the new one, never half of each: the text goes to a
/// file beside it first, which then takes its place. The file it replaces stays as `.bak`, if it read well.
pub fn write_safely(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::ErrorKind;
    // A link stays one, and the file it leads to is written: people keep their settings with other files of theirs.
    // Only where nothing can be written there, as in a system's store, does a file take the link's place.
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink()) {
        if let Ok(real) = path.canonicalize() {
            match replace(&real, path, text) {
                Err(e) if matches!(e.kind(), ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem) => {}
                done => return done,
            }
        }
    }
    replace(path, path, text)
}

/// Puts a file with this text in the place of `file`. The one before stays as the `.bak` of `path`, where
/// `read_safely` looks for it.
fn replace(file: &std::path::Path, path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    // one per process, as several windows can save at once
    let tmp = beside(file, &format!(".{}.tmp", std::process::id()));
    let write = || {
        let mut f = std::fs::File::create(&tmp)?;
        #[cfg(unix)]
        if let Some(m) = std::fs::symlink_metadata(file).ok().filter(|m| m.is_file()) {
            let _ = f.set_permissions(m.permissions());
        }
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        if sound_text(file).is_some() {
            let bak_tmp = beside(path, &format!(".{}.bak.tmp", std::process::id()));
            if std::fs::copy(file, &bak_tmp).and_then(|_| std::fs::rename(&bak_tmp, beside(path, ".bak"))).is_err() {
                let _ = std::fs::remove_file(&bak_tmp);
            }
        }
        std::fs::rename(&tmp, file)
    };
    let done = write();
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// Reads a file written by `write_safely`; None when there is none. A damaged one is set aside as
/// `name.txt.damaged-<seconds since 1970>` and the `.bak` copy put back in its place. One that can't be read right now
/// (another program has it open, say) is left alone, and the copy is read instead.
pub fn read_safely(path: &std::path::Path) -> Option<String> {
    let bak = || sound_text(&beside(path, ".bak"));
    match std::fs::read(path) {
        Ok(b) if sound(&b) => String::from_utf8(b).ok(),
        Ok(_) => {
            let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let aside = beside(path, &format!(".damaged-{secs}"));
            log::warn!("the settings file was damaged: kept as {}, the copy from before is used", aside.file_name().unwrap_or_default().to_string_lossy());
            let Some(text) = bak() else {
                let _ = std::fs::rename(path, &aside);
                return None;
            };
            // While the good one can't be written, on a full disk say, the damaged one stays where it is: without a file
            // there, the next to read would take it for the first start.
            if std::fs::copy(path, &aside).and_then(|_| write_safely(path, &text)).is_err() {
                let _ = std::fs::remove_file(&aside);
            }
            Some(text)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            log::warn!("couldn't read the settings file, using the copy from before: {e}");
            bak()
        }
    }
}

/// Opens a file to read it, and only a plain one: opening a pipe waits for somebody to write to it, and neither a pipe
/// nor a device ever has to end. Anyone who can write to a shared folder can put one there, under any name.
pub fn open_plain(path: &Path) -> std::io::Result<std::fs::File> {
    let mut how = std::fs::OpenOptions::new();
    how.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut how, libc::O_NONBLOCK);
    let file = how.open(path)?;
    if file.metadata()?.is_file() { Ok(file) } else { Err(not_plain()) }
}

/// Why `open_plain` doesn't open something.
pub fn not_plain() -> std::io::Error {
    std::io::Error::other(crate::i18n::tr("It's a pipe or a device, not a file"))
}

/// Where the log goes:
/// `%LOCALAPPDATA%\Daleris\logs`, `~/Library/Logs/Daleris` or `~/.local/state/daleris`, or those of the nightly build.
pub fn log_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    return std::env::var_os("LOCALAPPDATA").map(|a| PathBuf::from(a).join(NAME).join("logs")); // i18n-ignore: folder name
    #[cfg(target_os = "macos")]
    return env_dir("HOME").map(|h| h.join("Library/Logs").join(NAME));
    #[cfg(not(any(windows, target_os = "macos")))]
    return env_dir("XDG_STATE_HOME").or_else(|| env_dir("HOME").map(|h| h.join(".local/state"))).map(|d| d.join(ID));
}

/// A path as plain letters, for a line of words with a tab or a `|` between them. Byte by byte, so any name gets through,
/// also one that isn't valid Unicode.
pub fn esc(p: &Path) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for &b in p.as_os_str().as_encoded_bytes() {
        if (0x20..0x7f).contains(&b) && b != b'%' && b != b'|' {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// The path `esc` wrote.
pub fn unesc(s: &str) -> PathBuf {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |k: usize| b.get(k).and_then(|c| (*c as char).to_digit(16)).map(|d| d as u8);
        match (b[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(h), Some(l)) => {
                out.push(h << 4 | l);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    // SAFETY: `esc` made it from the bytes of a path, in this same program: at the other end of a pipe nobody else holds, or in a file of its own
    PathBuf::from(unsafe { std::ffi::OsString::from_encoded_bytes_unchecked(out) })
}

/// A name or path to know an item by: itself, or what `esc` makes of one that isn't valid Unicode, as two of those can
/// look the same. That starts with a zero, which no name can hold.
pub fn key_of(name: &std::ffi::OsStr) -> std::borrow::Cow<'_, str> {
    name.to_str().map_or_else(|| format!("\0{}", esc(Path::new(name))).into(), Into::into)
}

/// The name or path `key_of` made it from.
pub fn path_of_key(key: &str) -> PathBuf {
    key.strip_prefix('\0').map_or_else(|| PathBuf::from(key), unesc)
}

/// Null-terminated UTF-16 for Win32 calls.
#[cfg(windows)]
pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// "file10" sorts after "file9", and "ärzte" beside "apfel", like Explorer. Both are in lower case.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let plain = by_bytes(a.as_bytes(), b.as_bytes());
    if a.is_ascii() && b.is_ascii() {
        return plain;
    }
    // ponytail: made for each comparison, which only names with such letters pay for
    by_bytes(without_accents(a).as_bytes(), without_accents(b).as_bytes()).then(plain)
}

/// The Latin letters without what's above, below or through them. A Mac writes an accent as a character of its own.
fn without_accents(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        out.push_str(match c {
            '\u{300}'..='\u{36f}' => "",
            'à'..='å' | 'ā' | 'ă' | 'ą' => "a",
            'æ' => "ae",
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
            'ď' | 'đ' | 'ð' => "d",
            'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
            'ĥ' | 'ħ' => "h",
            'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
            'ĵ' => "j",
            'ķ' => "k",
            'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
            'ñ' | 'ń' | 'ņ' | 'ň' => "n",
            'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
            'œ' => "oe",
            'ŕ' | 'ŗ' | 'ř' => "r",
            'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
            'ß' => "ss",
            'ţ' | 'ť' | 'ŧ' | 'ț' => "t",
            'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
            'ŵ' => "w",
            'ý' | 'ÿ' | 'ŷ' => "y",
            'ź' | 'ż' | 'ž' => "z",
            c => {
                out.push(c);
                continue;
            }
        });
    }
    out
}

fn by_bytes(a: &[u8], b: &[u8]) -> Ordering {
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        let (ca, cb) = (a[i], b[j]);
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let si = i;
            while i < a.len() && a[i].is_ascii_digit() {
                i += 1;
            }
            let sj = j;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let na = trim_zeros(&a[si..i]);
            let nb = trim_zeros(&b[sj..j]);
            let ord = na.len().cmp(&nb.len()).then_with(|| na.cmp(nb));
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            if ca != cb {
                return ca.cmp(&cb);
            }
            i += 1;
            j += 1;
        }
    }
    (a.len() - i).cmp(&(b.len() - j))
}

fn trim_zeros(s: &[u8]) -> &[u8] {
    let n = s.iter().take_while(|&&c| c == b'0').count();
    &s[n.min(s.len().saturating_sub(1))..]
}

pub fn fmt_size(n: u64) -> String {
    const U: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if n < 1024 {
        return format!("{n} B");
    }
    let mut v = n as f64 / 1024.0;
    let mut u = 0;
    while v >= 1024.0 && u < U.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if v >= 100.0 {
        format!("{:.0} {}", v, U[u])
    } else {
        format!("{} {}", decimal(format!("{v:.1}")), U[u])
    }
}

/// A number as written in the language shown: "2.5" becomes "2,5" in German and Italian.
fn decimal(s: String) -> String {
    s.replace('.', &crate::i18n::decimal().to_string())
}

/// 1,234,567 in English, 1.234.567 in German and Italian.
pub fn fmt_count(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(crate::i18n::thousands());
        }
        out.push(c);
    }
    out
}

pub fn fmt_duration(d: std::time::Duration) -> String {
    let ms = d.as_secs_f64() * 1000.0;
    if ms < 10.0 {
        format!("{} ms", decimal(format!("{ms:.2}")))
    } else if ms < 1000.0 {
        format!("{ms:.0} ms")
    } else {
        format!("{} s", decimal(format!("{:.1}", ms / 1000.0)))
    }
}

/// FILETIME (100ns ticks since 1601) to a local date and time as written in the language shown: "2026-11-02 09:12",
/// "02.11.2026 09:12" in German, "02/11/2026 09:12" in Italian.
pub fn fmt_filetime(ft: u64) -> String {
    if ft == 0 {
        return String::new();
    }
    let st = filetime_local(ft);
    match crate::i18n::current() {
        crate::i18n::Lang::En => format!("{:04}-{:02}-{:02} {:02}:{:02}", st.year, st.month, st.day, st.hour, st.minute),
        crate::i18n::Lang::De => format!("{:02}.{:02}.{:04} {:02}:{:02}", st.day, st.month, st.year, st.hour, st.minute),
        crate::i18n::Lang::It => format!("{:02}/{:02}/{:04} {:02}:{:02}", st.day, st.month, st.year, st.hour, st.minute),
    }
}

/// A calendar date and time in the local time zone.
pub struct LocalTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
}

#[cfg(windows)]
pub fn filetime_local(ft: u64) -> LocalTime {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
    use windows::Win32::System::Time::FileTimeToSystemTime;
    let f = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
    let mut local = FILETIME::default();
    let mut st = SYSTEMTIME::default();
    unsafe {
        let _ = FileTimeToLocalFileTime(&f, &mut local);
        let _ = FileTimeToSystemTime(&local, &mut st);
    }
    LocalTime { year: st.wYear as i32, month: st.wMonth as u32, day: st.wDay as u32, hour: st.wHour as u32, minute: st.wMinute as u32 }
}

#[cfg(not(windows))]
pub fn filetime_local(ft: u64) -> LocalTime {
    let secs = (ft / 10_000_000) as i64 - crate::fscommon::UNIX_EPOCH_AS_FILETIME_SECS as i64;
    let t: libc::time_t = secs as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::localtime_r(&t, &mut tm);
    }
    LocalTime { year: tm.tm_year + 1900, month: (tm.tm_mon + 1) as u32, day: tm.tm_mday as u32, hour: tm.tm_hour as u32, minute: tm.tm_min as u32 }
}

pub fn now_filetime() -> u64 {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    (d.as_secs() + 11_644_473_600) * 10_000_000 + d.subsec_nanos() as u64 / 100
}

pub const FT_DAY: u64 = 24 * 3600 * 10_000_000;

/// When the clock here showed what `wall` says when read as UTC. Goes by `filetime_local`, so it agrees with the times
/// shown.
pub fn from_local(wall: u64) -> u64 {
    // how far the zone is off at a time, in whole minutes
    let off = |at: u64| {
        let l = filetime_local(at);
        let shown = filetime_from_ymd(l.year as i64, l.month as i64, l.day as i64).unwrap_or(at) as i64 + (l.hour as i64 * 60 + l.minute as i64) * 600_000_000;
        shown - (at as i64 / 600_000_000 * 600_000_000)
    };
    // the clocks may change between that time in UTC and here
    let near = wall.saturating_add_signed(-off(wall));
    wall.saturating_add_signed(-off(near))
}

/// When the day `days` after this date begins here. None for a date there isn't, such as 2026-02-31.
pub fn local_day(y: i64, m: i64, d: i64, days: i64) -> Option<u64> {
    let date = filetime_from_ymd(y, m, d)?;
    let next_month = if m == 12 { filetime_from_ymd(y + 1, 1, 1) } else { filetime_from_ymd(y, m + 1, 1) };
    (date < next_month?).then(|| from_local(date.saturating_add_signed(days * FT_DAY as i64)))
}

/// FILETIME for the start of a calendar date in UTC.
pub fn filetime_from_ymd(y: i64, m: i64, d: i64) -> Option<u64> {
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || y < 1601 {
        return None;
    }
    // days from civil (Howard Hinnant)
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days_unix = era * 146097 + doe - 719468;
    let secs = days_unix * 86400 + 11_644_473_600;
    if secs < 0 {
        return None;
    }
    Some(secs as u64 * 10_000_000)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Folder,
    Image,
    Video,
    Audio,
    Document,
    Code,
    Archive,
    App,
    Other,
}

pub fn kind_of(ext: &str, is_dir: bool) -> Kind {
    if is_dir {
        return Kind::Folder;
    }
    match ext {
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "ico" | "tif" | "tiff" | "heic" | "svg" | "avif" | "raw" | "psd" => Kind::Image,
        "mp4" | "mkv" | "mov" | "avi" | "wmv" | "webm" | "m4v" | "flv" | "mpg" | "mpeg" => Kind::Video,
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "wma" | "opus" | "mid" => Kind::Audio,
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "rtf" | "txt" | "md" | "csv" | "epub" => Kind::Document,
        "rs" | "c" | "h" | "cpp" | "hpp" | "cs" | "js" | "ts" | "tsx" | "jsx" | "py" | "go" | "java" | "kt" | "lua" | "luau" | "json" | "toml"
        | "yaml" | "yml" | "xml" | "html" | "htm" | "css" | "scss" | "sh" | "ps1" | "bat" | "cmd" | "sql" | "ini" | "cfg" | "log" | "swift"
        | "rb" | "php" => Kind::Code,
        "zip" | "7z" | "rar" | "tar" | "gz" | "bz2" | "xz" | "zst" | "cab" | "iso" => Kind::Archive,
        "exe" | "msi" | "dll" | "lnk" | "appx" | "msix" | "com" | "scr" => Kind::App,
        _ => Kind::Other,
    }
}

pub fn kind_from_word(w: &str) -> Option<Kind> {
    Some(match w {
        "folder" | "dir" | "folders" => Kind::Folder,
        "image" | "picture" | "photo" | "pic" | "images" => Kind::Image,
        "video" | "movie" | "videos" => Kind::Video,
        "audio" | "music" | "sound" => Kind::Audio,
        "doc" | "document" | "docs" => Kind::Document,
        "code" | "source" => Kind::Code,
        "archive" | "zip" | "compressed" => Kind::Archive,
        "app" | "program" | "exe" => Kind::App,
        _ => return None,
    })
}

/// Text-ish files we can preview by reading their bytes.
pub fn is_text_ext(ext: &str) -> bool {
    matches!(kind_of(ext, false), Kind::Code)
        || matches!(
            ext,
            "txt" | "md" | "csv" | "tsv" | "gitignore" | "env" | "lock" | "conf" | "properties" | "nfo" | "srt" | "vtt" | "svg" | "rst" | "tex"
        )
}

/// Simple `*` / `?` wildcard match on already-lowercased input.
pub fn glob_match(pat: &[u8], s: &[u8]) -> bool {
    let (mut p, mut i) = (0usize, 0usize);
    let (mut star, mut mark) = (usize::MAX, 0usize);
    while i < s.len() {
        if p < pat.len() && (pat[p] == b'?' || pat[p] == s[i]) {
            i += 1;
            // `?` takes a whole character, which can be several bytes
            while pat[p] == b'?' && i < s.len() && s[i] & 0xC0 == 0x80 {
                i += 1;
            }
            p += 1;
        } else if p < pat.len() && pat[p] == b'*' {
            star = p;
            p += 1;
            mark = i;
        } else if star != usize::MAX {
            p = star + 1;
            mark += 1;
            i = mark;
        } else {
            return false;
        }
    }
    while p < pat.len() && pat[p] == b'*' {
        p += 1;
    }
    p == pat.len()
}

pub fn ext_of(name: &str, is_dir: bool) -> String {
    if is_dir {
        return String::new();
    }
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() => name[i + 1..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A pipe nobody ever writes to: opening it the usual way waits for good.
    #[cfg(unix)]
    pub fn pipe(at: &Path) {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::CString::new(at.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    }

    #[test]
    fn letters_with_accents_sort_beside_their_own() {
        let mut names = ["zebra", "über", "ärzte", "otto", "apfel", "èz", "öl", "arzt", "a\u{308}rzte 2", "straße", "strasse", "file10", "file9", "日記"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, ["apfel", "arzt", "ärzte", "a\u{308}rzte 2", "èz", "file9", "file10", "öl", "otto", "strasse", "straße", "über", "zebra", "日記"]);
    }

    #[test]
    fn a_damaged_settings_file_is_kept_aside_and_the_copy_used() {
        let dir = std::env::temp_dir().join(format!("daleris-safe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.txt");
        assert_eq!(read_safely(&file), None, "no file yet");
        write_safely(&file, "a=1\n").unwrap();
        assert!(!beside(&file, ".bak").exists(), "nothing to keep the first time");
        write_safely(&file, "a=2\n").unwrap();
        assert_eq!(std::fs::read_to_string(beside(&file, ".bak")).unwrap(), "a=1\n", "the one before is kept");
        assert_eq!(read_safely(&file).as_deref(), Some("a=2\n"));
        // what a power cut can leave
        std::fs::write(&file, [0u8; 16]).unwrap();
        assert_eq!(read_safely(&file).as_deref(), Some("a=1\n"), "the copy from before");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "a=1\n", "and put back in place");
        let names: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(names.iter().any(|n| n.starts_with("settings.txt.damaged-")), "the damaged one is kept: {names:?}");
        assert!(!names.iter().any(|n| n.ends_with(".tmp")), "no temporary files left: {names:?}");
        // a damaged file never replaces the good copy
        std::fs::write(&file, "").unwrap();
        write_safely(&file, "a=3\n").unwrap();
        assert_eq!(std::fs::read_to_string(beside(&file, ".bak")).unwrap(), "a=1\n");
        // nor is it gone while nothing can be written: a folder is where the new file would be
        std::fs::write(&file, "").unwrap();
        std::fs::create_dir(beside(&file, &format!(".{}.tmp", std::process::id()))).unwrap();
        for _ in 0..2 {
            assert_eq!(read_safely(&file).as_deref(), Some("a=1\n"), "each time it's read");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(unix)]
    fn a_linked_settings_file_stays_a_link() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("daleris-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("dotfiles")).unwrap();
        let (file, real) = (dir.join("settings.txt"), dir.join("dotfiles/daleris.txt"));
        std::fs::write(&real, "a=1\n").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink("dotfiles/daleris.txt", &file).unwrap();
        write_safely(&file, "a=2\n").unwrap();
        assert!(std::fs::symlink_metadata(&file).unwrap().is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "a=2\n", "what it leads to is written");
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600, "and stays as private as it was");
        assert_eq!(std::fs::read_to_string(beside(&file, ".bak")).unwrap(), "a=1\n", "the copy is where it's looked for");
        assert_eq!(std::fs::read_dir(dir.join("dotfiles")).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
