//! Archives opened like folders: ZIP, 7z, RAR and tar, the last also packed with gzip, bzip2, xz or Zstandard.
//!
//! A path goes on into an archive as it does into a folder: `C:\a\photos.zip\2026\beach.jpg`. `of` says where the
//! archive ends and its inside begins. What's inside is only read; taking it out is a copy like any other, done by
//! `fileops`. Names come from strangers: `clean` keeps them inside, whatever they say.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::fscommon::{Entry, FailKind, FolderError, RawEntry, A_DIR, lower_of};
use crate::i18n::{tr, tx};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Zip,
    SevenZ,
    Rar,
    Tar(Packed),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Packed {
    Not,
    Gz,
    Bz2,
    Xz,
    Zst,
}

const ENDINGS: [(&str, Format); 14] = [
    (".zip", Format::Zip),
    (".7z", Format::SevenZ),
    (".rar", Format::Rar),
    (".tar", Format::Tar(Packed::Not)),
    (".tar.gz", Format::Tar(Packed::Gz)),
    (".tgz", Format::Tar(Packed::Gz)),
    (".tar.bz2", Format::Tar(Packed::Bz2)),
    (".tbz2", Format::Tar(Packed::Bz2)),
    (".tbz", Format::Tar(Packed::Bz2)),
    (".tar.xz", Format::Tar(Packed::Xz)),
    (".txz", Format::Tar(Packed::Xz)),
    (".tar.zst", Format::Tar(Packed::Zst)),
    (".tzst", Format::Tar(Packed::Zst)),
    (".tar.zstd", Format::Tar(Packed::Zst)),
];

/// The format a name stands for, and how long its ending is.
fn ending(name: &str) -> Option<(Format, usize)> {
    let fits = |end: &str| name.len() > end.len() && name.as_bytes()[name.len() - end.len()..].eq_ignore_ascii_case(end.as_bytes());
    ENDINGS.iter().filter(|(e, _)| fits(e)).max_by_key(|(e, _)| e.len()).map(|(e, f)| (*f, e.len()))
}

/// Is it an archive that opens like a folder, going by its name?
pub fn is_name(name: &str) -> bool {
    ending(name).is_some()
}

pub fn format(name: &str) -> Option<Format> {
    ending(name).map(|e| e.0)
}

/// "photos.tar.gz" is "photos".
pub fn stem(name: &str) -> &str {
    ending(name).map_or(name, |(_, n)| &name[..name.len() - n])
}

/// The archive a path leads into, and the way from there, with `/` between the parts and empty for the archive itself.
/// Looks at the disk only for a part that's called like an archive, and remembers what it saw for a few seconds.
pub fn of(path: &Path) -> Option<(PathBuf, String)> {
    // one on a server is fetched first, and then it's one on the disk
    if crate::remote::is_remote(path) {
        return None;
    }
    static SEEN: Mutex<Vec<(PathBuf, bool, Instant)>> = Mutex::new(Vec::new());
    let mut at = PathBuf::new();
    let mut parts = path.components();
    while let Some(c) = parts.next() {
        at.push(c);
        let std::path::Component::Normal(name) = c else { continue };
        if !name.to_str().is_some_and(is_name) {
            continue;
        }
        let known = SEEN.lock().unwrap_or_else(PoisonError::into_inner).iter().find(|(p, _, when)| *p == at && when.elapsed() < Duration::from_secs(5)).map(|s| s.1);
        let file = known.unwrap_or_else(|| {
            let is = std::fs::metadata(&at).is_ok_and(|m| m.is_file());
            let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
            seen.retain(|(p, _, when)| *p != at && when.elapsed() < Duration::from_secs(5));
            seen.push((at.clone(), is, Instant::now()));
            is
        });
        if file {
            let inside: Vec<String> = parts.map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
            return Some((at, inside.join("/")));
        }
    }
    None
}

/// How an archive is packed. Which format it is, its name says.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Packing {
    /// how strongly, one of the three steps from fast to small
    pub strength: usize,
    /// only for ZIP and 7z
    pub password: Option<String>,
}

impl Default for Packing {
    fn default() -> Packing {
        Packing { strength: 1, password: None }
    }
}

/// Is it something in an archive, rather than on the disk?
pub fn is_inside(path: &Path) -> bool {
    of(path).is_some_and(|(_, inside)| !inside.is_empty())
}

/// Something in an archive.
#[derive(Clone, Debug)]
pub struct Found {
    /// the way to it, with `/` between the parts
    pub path: String,
    pub dir: bool,
    pub size: u64,
    /// as a FILETIME; 0 when the archive doesn't say
    pub mtime: u64,
    /// the permission bits it had on Unix
    #[cfg_attr(not(unix), allow(dead_code))]
    pub mode: Option<u32>,
    /// it needs the password
    pub locked: bool,
    /// a link, and where it leads if that's known here
    pub link: Option<String>,
}

#[derive(Debug)]
pub enum Problem {
    /// it needs a password: there was none, or a wrong one
    Password { wrong: bool },
    /// what it is, or what it says about itself, can't be right
    Broken(String),
    /// the disk
    Io(io::Error),
    /// whoever takes what's read said to stop
    Stopped(io::Error),
}

impl Problem {
    pub fn say(&self) -> String {
        match self {
            Problem::Password { wrong: false } => tr("The archive needs a password").into(),
            Problem::Password { wrong: true } => tr("That isn't the archive's password").into(),
            Problem::Broken(why) => trf!("The archive is damaged or of an unknown kind ({error})", error = why),
            Problem::Io(e) | Problem::Stopped(e) => e.to_string(),
        }
    }
}

/// Takes what's read out of an archive, one item after the other.
pub trait Out {
    /// The item with this number comes next. False if it isn't wanted after all.
    fn begin(&mut self, item: usize) -> io::Result<bool>;
    fn data(&mut self, bytes: &[u8]) -> io::Result<()>;
    /// All of it came, and what the archive knows to check it by agrees.
    fn end(&mut self) -> io::Result<()>;
    /// It couldn't be read, or not all of it.
    fn failed(&mut self, item: usize, why: &str) -> io::Result<()>;
}

/// An archive with the list of what's in it, read once.
pub struct Archive {
    file: PathBuf,
    format: Format,
    /// a packed tar that can be read, but whose checksum at the very end is wrong or missing
    pub damaged: bool,
    pub items: Vec<Found>,
    /// which file this is the list of
    stamp: (u64, Option<std::time::SystemTime>),
    password: Option<String>,
    /// the password as `check` found it's written in a ZIP, when that's not UTF-8
    written: Mutex<Option<Vec<u8>>>,
    /// by folder: the names in it, and the item each is; a folder the archive only implies is none
    tree: HashMap<String, Vec<(String, Option<usize>)>>,
    zip: Option<zip::ZipArchive<Shared>>,
}

/// The passwords people gave, by archive, for as long as the program runs.
static PASSWORDS: Mutex<Option<HashMap<PathBuf, String>>> = Mutex::new(None);

pub fn set_password(file: &Path, password: &str) {
    PASSWORDS.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_with(HashMap::new).insert(file.to_path_buf(), password.to_string());
}

pub fn password(file: &Path) -> Option<String> {
    PASSWORDS.lock().unwrap_or_else(PoisonError::into_inner).as_ref()?.get(file).cloned()
}

/// A password as programs write it into a ZIP, which doesn't say how: UTF-8, then the code pages of DOS (437 and 850) and
/// Windows (1252) for whichever has all its letters.
fn in_code_pages(word: &str) -> Vec<Vec<u8>> {
    // from 0x80 on
    const DOS_437: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡\u{ab}\u{bb}░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙\u{b7}√ⁿ²■\u{a0}";
    const DOS_850: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜø£Ø×ƒáíóúñÑªº¿®¬½¼¡\u{ab}\u{bb}░▒▓│┤ÁÂÀ©╣║╗╝¢¥┐└┴┬├─┼ãÃ╚╔╩╦╠═╬¤ðÐÊËÈıÍÎÏ┘┌█▄¦Ì▀ÓßÔÒõÕµþÞÚÛÙýÝ¯´\u{ad}±‗¾¶§÷¸°¨\u{b7}¹³²■\u{a0}";
    // up to 0x9F, and the rest is as in Unicode
    const WINDOWS_1252: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š\u{2039}Œ\u{8d}Ž\u{8f}\u{90}‘’“”\u{2022}\u{2013}\u{2014}˜™š\u{203a}œ\u{9d}žŸ";
    let high = |page: &str, c: char| page.chars().position(|p| p == c).map(|i| 0x80 + i as u8);
    let write = |of: &dyn Fn(char) -> Option<u8>| word.chars().map(|c| if c.is_ascii() { Some(c as u8) } else { of(c) }).collect::<Option<Vec<u8>>>();
    let pages = [write(&|c| high(DOS_437, c)), write(&|c| high(DOS_850, c)), write(&|c| high(WINDOWS_1252, c).or(u8::try_from(c).ok().filter(|b| *b >= 0xa0)))];
    let mut all = vec![word.as_bytes().to_vec()];
    for bytes in pages.into_iter().flatten() {
        if !all.contains(&bytes) {
            all.push(bytes);
        }
    }
    all
}

/// Reads one file from many places at once: each copy has a place of its own.
#[derive(Clone)]
struct Shared {
    file: Arc<File>,
    at: u64,
    len: u64,
}

impl Read for Shared {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_read(&*self.file, buf, self.at)?;
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::read_at(&*self.file, buf, self.at)?;
        self.at += n as u64;
        Ok(n)
    }
}

impl Seek for Shared {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
            SeekFrom::Current(n) => self.at.checked_add_signed(n),
        };
        self.at = at.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

/// A name as it's safe to use, with `/` between its parts; None for one that would lead out of the archive.
fn clean(name: &str, backslash: bool) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    for part in name.split(|c| c == '/' || (backslash && c == '\\')) {
        match part {
            "" | "." => {}
            ".." => return None,
            p => out.push(if cfg!(windows) { for_windows(p) } else { p.replace('\0', "_") }),
        }
    }
    (!out.is_empty()).then(|| out.join("/"))
}

/// A part of a name with what Windows can't have in one changed: `a:b` would write into a hidden stream of `a`, and
/// `CON` or `a.` mean something else than they say.
pub fn for_windows(part: &str) -> String {
    let mut s: String = part.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect();
    if s.ends_with(['.', ' ']) {
        s.pop();
        s.push('_');
    }
    let first = s.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let device = matches!(first.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || (first.len() == 4 && (first.starts_with("COM") || first.starts_with("LPT")) && first.as_bytes()[3].is_ascii_digit()); // i18n-ignore: names Windows keeps for itself
    if device { format!("_{s}") } else { s }
}

/// A date and time in this PC's zone, as ZIP and old RAR keep them.
fn from_local(year: i64, month: i64, day: i64, secs: i64) -> u64 {
    let Some(as_utc) = crate::util::filetime_from_ymd(year, month, day).and_then(|d| d.checked_add_signed(secs * 10_000_000)) else { return 0 };
    let l = crate::util::filetime_local(as_utc);
    let shown = crate::util::filetime_from_ymd(l.year as i64, l.month as i64, l.day as i64).unwrap_or(as_utc) as i64 + (l.hour as i64 * 60 + l.minute as i64) * 600_000_000;
    // how far the zone is off, in whole minutes
    let off = shown - (as_utc as i64 / 600_000_000 * 600_000_000);
    as_utc.saturating_add_signed(-off)
}

fn from_system(t: std::time::SystemTime) -> u64 {
    t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| crate::fscommon::unix_secs_to_filetime(d.as_secs() as i64, d.subsec_nanos()))
}

fn zip_problem(e: zip::result::ZipError) -> Problem {
    use zip::result::ZipError as Z;
    match e {
        Z::InvalidPassword => Problem::Password { wrong: true },
        Z::UnsupportedArchive(Z::PASSWORD_REQUIRED) => Problem::Password { wrong: false },
        Z::Io(e) if e.raw_os_error().is_some() => Problem::Io(e),
        e => Problem::Broken(e.to_string()),
    }
}

fn seven_problem(e: sevenz_rust2::Error, password: bool) -> Problem {
    use sevenz_rust2::Error as S;
    match e {
        S::PasswordRequired => Problem::Password { wrong: password },
        S::MaybeBadPassword(_) => Problem::Password { wrong: true },
        S::Io(e, _) | S::FileOpen(e, _) if e.raw_os_error().is_some() => Problem::Io(e),
        e => Problem::Broken(e.to_string()),
    }
}

fn rar_problem(e: rarchive::Error) -> Problem {
    use rarchive::Error as R;
    match e {
        R::NeedPassword => Problem::Password { wrong: false },
        R::BadPassword => Problem::Password { wrong: true },
        R::Io(e) => Problem::Io(e),
        e => Problem::Broken(e.to_string()),
    }
}

fn tar_reader(file: File, packed: Packed) -> io::Result<Box<dyn Read>> {
    let r = io::BufReader::with_capacity(256 << 10, file);
    Ok(match packed {
        Packed::Not => Box::new(r),
        Packed::Gz => Box::new(flate2::bufread::MultiGzDecoder::new(r)),
        Packed::Bz2 => Box::new(bzip2::bufread::MultiBzDecoder::new(r)),
        Packed::Xz => Box::new(lzma_rust2::XzReader::new(r, true)),
        Packed::Zst => Box::new(zstd::stream::read::Decoder::with_buffer(r)?),
    })
}

/// Reads what's behind the last file of a packed tar, where the checksum is, and says whether that or anything else is
/// wrong. Something after the end that isn't part of it, as zeros from a tape, does no harm.
/// ponytail: up to nine bytes too many after a gzip look to its reader like one that was cut short.
fn ends_badly(mut rest: impl Read) -> bool {
    const AFTER_THE_END: [&str; 5] = ["invalid gzip header", "bzip2: bz2 header missing", "Unknown frame descriptor", "stream padding size not multiple of 4", "invalid data after stream"]; // i18n-ignore: what the libraries say
    io::copy(&mut rest, &mut io::sink()).is_err_and(|e| !AFTER_THE_END.contains(&e.to_string().as_str()))
}

pub const DAMAGED: &str = tx("The archive is damaged, so what came out of it can be wrong");

/// Whether what comes out of the archive this path leads into can be wrong.
pub fn is_damaged(path: &Path) -> bool {
    of(path).and_then(|(file, _)| open(&file).ok()).is_some_and(|a| a.damaged)
}

/// The archive at `file`. The last few are kept, so going about in one doesn't read its list again.
pub fn open(file: &Path) -> Result<Arc<Archive>, Problem> {
    static OPEN: Mutex<Vec<Arc<Archive>>> = Mutex::new(Vec::new());
    let md = std::fs::metadata(file).map_err(Problem::Io)?;
    let (stamp, password) = ((md.len(), md.modified().ok()), password(file));
    let is = |a: &Arc<Archive>| a.file == file && a.stamp == stamp && a.password == password;
    if let Some(a) = OPEN.lock().unwrap_or_else(PoisonError::into_inner).iter().find(|a| is(a)) {
        return Ok(a.clone());
    }
    let a = Arc::new(Archive::read(file, stamp, password)?);
    let mut kept = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
    kept.retain(|k| k.file != file);
    kept.push(a.clone());
    if kept.len() > 4 {
        kept.remove(0);
    }
    Ok(a)
}

impl Archive {
    fn read(file: &Path, stamp: (u64, Option<std::time::SystemTime>), password: Option<String>) -> Result<Archive, Problem> {
        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let (format, _) = ending(&name).ok_or_else(|| Problem::Broken(name))?;
        let mut items = Vec::new();
        let mut zip = None;
        let mut damaged = false;
        // a name that leads out of the archive keeps its number, as the items are read by those, and is never shown
        let mut add = |name: &str, backslash: bool, f: Found| items.push(Found { path: clean(name, backslash).unwrap_or_default(), ..f });
        match format {
            Format::Zip => {
                let f = File::open(file).map_err(Problem::Io)?;
                let shared = Shared { file: Arc::new(f), at: 0, len: stamp.0 };
                let mut z = zip::ZipArchive::new(shared).map_err(zip_problem)?;
                for i in 0..z.len() {
                    let f = z.by_index_raw(i).map_err(zip_problem)?;
                    let name = f.name().map_err(zip_problem)?.into_owned();
                    let dir = f.is_dir() || name.ends_with('\\');
                    let mtime = f.extra_data().and_then(|x| unix_time(&x)).unwrap_or_else(|| {
                        f.last_modified().map_or(0, |t| from_local(t.year().into(), t.month().into(), t.day().into(), i64::from(t.hour()) * 3600 + i64::from(t.minute()) * 60 + i64::from(t.second())))
                    });
                    add(&name, true, Found { path: String::new(), dir, size: f.size(), mtime, mode: f.unix_mode().map(|m| m & 0o777), locked: f.encrypted(), link: f.is_symlink().then(String::new) });
                }
                zip = Some(z);
            }
            Format::SevenZ => {
                let word = password.as_deref().map_or_else(sevenz_rust2::Password::empty, sevenz_rust2::Password::from);
                let a = sevenz_rust2::Archive::open_with_password(file, &word).map_err(|e| seven_problem(e, password.is_some()))?;
                for (i, f) in a.files.iter().enumerate() {
                    let mtime = if f.has_last_modified_date { u64::from(f.last_modified_date()) } else { 0 };
                    let unix = f.windows_attributes() >> 16;
                    let link = (unix & 0o170000 == 0o120000).then(String::new);
                    add(f.name(), true, Found { path: String::new(), dir: f.is_directory(), size: f.size(), mtime, mode: (unix != 0).then_some(unix & 0o777), locked: a.is_file_encrypted(i), link });
                }
            }
            Format::Rar => {
                let a = rarchive::Archive::open_with_password(file, password.as_deref()).map_err(rar_problem)?;
                for f in a.entries() {
                    let dos = |d: u32| {
                        let (day, time) = (i64::from(d >> 16), i64::from(d & 0xffff));
                        from_local(1980 + (day >> 9), day >> 5 & 15, day & 31, (time >> 11) * 3600 + (time >> 5 & 63) * 60 + (time & 31) * 2)
                    };
                    let mtime = f.mtime.map(from_system).or(f.dos_time.map(dos)).unwrap_or(0);
                    add(&f.name, true, Found { path: String::new(), dir: f.is_dir, size: f.size, mtime, mode: None, locked: f.encrypted, link: f.is_link.then(String::new) });
                }
            }
            Format::Tar(packed) => {
                let mut t = tar::Archive::new(tar_reader(File::open(file).map_err(Problem::Io)?, packed).map_err(Problem::Io)?);
                let broken = |e: io::Error| if e.raw_os_error().is_some() { Problem::Io(e) } else { Problem::Broken(e.to_string()) };
                for e in t.entries().map_err(broken)? {
                    let e = e.map_err(broken)?;
                    let h = e.header();
                    let kind = h.entry_type();
                    let link = (kind.is_symlink() || kind.is_hard_link()).then(|| if kind.is_symlink() { e.link_name_bytes().map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default() } else { String::new() });
                    // devices and the like are nothing to take out, and have no place in a list of files
                    let plain = kind.is_file() || kind.is_dir() || link.is_some() || kind.is_contiguous() || kind.is_gnu_sparse();
                    let name = if plain { String::from_utf8_lossy(&e.path_bytes()).into_owned() } else { String::new() };
                    let mtime = h.mtime().map_or(0, |s| crate::fscommon::unix_secs_to_filetime(s as i64, 0));
                    add(&name, false, Found { path: String::new(), dir: kind.is_dir(), size: e.size(), mtime, mode: h.mode().ok().map(|m| m & 0o777), locked: false, link });
                }
                damaged = packed != Packed::Not && ends_badly(t.into_inner());
            }
        }
        let tree = tree(&items);
        Ok(Archive { file: file.to_path_buf(), format, damaged, items, stamp, password, written: Mutex::new(None), tree, zip })
    }

    /// The names at the top.
    pub fn top(&self) -> Vec<String> {
        self.names("").unwrap_or_default().iter().map(|(n, _)| n.clone()).collect()
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    /// The numbers of the items at `inside` and below, all of them for "".
    pub fn below(&self, inside: &str) -> Vec<usize> {
        let under = |p: &str| inside.is_empty() || p == inside || p.strip_prefix(inside).is_some_and(|r| r.starts_with('/'));
        self.items.iter().enumerate().filter(|(_, f)| !f.path.is_empty() && under(&f.path)).map(|(i, _)| i).collect()
    }

    /// The names in a folder; None when there's no such folder.
    fn names(&self, inside: &str) -> Option<&[(String, Option<usize>)]> {
        self.tree.get(inside).map(Vec::as_slice)
    }

    pub fn found(&self, inside: &str) -> Option<Found> {
        let implied = || Found { path: inside.into(), dir: true, size: 0, mtime: 0, mode: None, locked: false, link: None };
        let (parent, name) = inside.rsplit_once('/').unwrap_or(("", inside));
        let (_, i) = self.names(parent)?.iter().find(|(n, _)| n == name)?;
        Some(i.map_or_else(implied, |i| self.items[i].clone()))
    }

    /// Whether several may read from it at the same time, each getting other items.
    pub fn in_parallel(&self) -> bool {
        self.format == Format::Zip
    }

    /// Whether the password there is, or none, is right for these, as far as that can be told without reading them all.
    pub fn check(&self, items: &[usize]) -> Result<(), Problem> {
        let Some(&first) = items.iter().filter(|&&i| self.items[i].locked && !self.items[i].dir).min_by_key(|&&i| self.items[i].size) else { return Ok(()) };
        let Some(word) = &self.password else { return Err(Problem::Password { wrong: false }) };
        match self.format {
            Format::Zip => {
                let mut z = self.zip.clone().ok_or_else(|| Problem::Broken(String::new()))?;
                for bytes in in_code_pages(word) {
                    let mut f = match z.by_index_decrypt(first, &bytes).map_err(zip_problem) {
                        Err(Problem::Password { .. }) => continue,
                        f => f?,
                    };
                    // the old way of ZIP lets one wrong password in 256 through, and then what comes out is no sense
                    match io::copy(&mut f, &mut io::sink()) {
                        Err(e) if e.raw_os_error().is_none() => {}
                        Err(e) => return Err(Problem::Io(e)),
                        Ok(_) => {
                            *self.written.lock().unwrap_or_else(PoisonError::into_inner) = Some(bytes);
                            return Ok(());
                        }
                    }
                }
                Err(Problem::Password { wrong: true })
            }
            Format::Rar => rarchive::Archive::open_with_password(&self.file, Some(word)).and_then(|a| a.verify_password()).map_err(rar_problem),
            _ => Ok(()),
        }
    }

    /// Reads the wanted items into `out`, in the order they're in the archive.
    pub fn extract(&self, wanted: &HashSet<usize>, out: &mut dyn Out) -> Result<(), Problem> {
        match self.format {
            Format::Zip => {
                let mut z = self.zip.clone().ok_or_else(|| Problem::Broken(String::new()))?;
                let mut order: Vec<usize> = wanted.iter().copied().collect();
                order.sort_unstable();
                let written = self.written.lock().unwrap_or_else(PoisonError::into_inner).clone();
                let word = written.or_else(|| self.password.as_ref().map(|w| w.as_bytes().to_vec()));
                for i in order {
                    let f = match &word {
                        Some(word) if self.items[i].locked => z.by_index_decrypt(i, word),
                        _ => z.by_index(i),
                    };
                    match f {
                        Ok(mut f) => pump(&mut f, i, out)?,
                        Err(e) => match zip_problem(e) {
                            p @ (Problem::Password { .. } | Problem::Io(_)) => return Err(p),
                            p => out.failed(i, &p.say()).map_err(Problem::Stopped)?,
                        },
                    }
                }
                Ok(())
            }
            Format::SevenZ => self.extract_7z(wanted, out),
            Format::Rar => {
                let a = rarchive::Archive::open_with_password(&self.file, self.password.as_deref()).map_err(rar_problem)?;
                let mut sink = RarSink { out, wanted, next: 0, open: false, stopped: None };
                let done = a.extract(&mut sink);
                match (sink.stopped, done) {
                    (Some(e), _) => Err(Problem::Stopped(e)),
                    (None, Err(e)) => Err(rar_problem(e)),
                    (None, Ok(())) => Ok(()),
                }
            }
            Format::Tar(packed) => {
                let mut t = tar::Archive::new(tar_reader(File::open(&self.file).map_err(Problem::Io)?, packed).map_err(Problem::Io)?);
                let broken = |e: io::Error| if e.raw_os_error().is_some() { Problem::Io(e) } else { Problem::Broken(e.to_string()) };
                let mut left = wanted.len();
                for (i, e) in t.entries().map_err(broken)?.enumerate() {
                    if left == 0 {
                        break;
                    }
                    let mut e = e.map_err(broken)?;
                    if wanted.contains(&i) {
                        pump(&mut e, i, out)?;
                        left -= 1;
                    }
                }
                Ok(())
            }
        }
    }

    fn extract_7z(&self, wanted: &HashSet<usize>, out: &mut dyn Out) -> Result<(), Problem> {
        let word = self.password.as_deref().map_or_else(sevenz_rust2::Password::empty, sevenz_rust2::Password::from);
        let locked = wanted.iter().any(|&i| self.items[i].locked);
        let problem = |e| match seven_problem(e, self.password.is_some()) {
            // a wrong password shows by what comes out making no sense
            Problem::Broken(_) if locked => Problem::Password { wrong: self.password.is_some() },
            p => p,
        };
        let mut r = sevenz_rust2::ArchiveReader::open(&self.file, word).map_err(problem)?;
        r.set_thread_count(std::thread::available_parallelism().map_or(1, |n| n.get().min(8)) as u32);
        // what's in each block that's wanted, so the others aren't unpacked, nor a block's rest
        let blocks = r.archive().stream_map.file_block_index.clone();
        let mut in_block: HashMap<Option<usize>, usize> = HashMap::new();
        for &i in wanted {
            *in_block.entry(blocks.get(i).copied().flatten()).or_default() += 1;
        }
        // the entries come by block, each block's in their order, then the empty ones
        let mut order: Vec<usize> = (0..blocks.len()).filter(|&i| blocks[i].is_some()).collect();
        order.sort_by_key(|&i| blocks[i]);
        order.extend((0..blocks.len()).filter(|&i| blocks[i].is_none()));
        let mut ends: HashMap<Option<usize>, usize> = HashMap::new();
        for (k, &i) in order.iter().enumerate() {
            ends.insert(blocks[i], k + 1);
        }
        let mut at = 0;
        let mut stopped = None;
        let done = r.for_each_entries_with_decision(|_, reader| {
            use sevenz_rust2::EntryDecision as D;
            let Some(&i) = order.get(at) else { return Ok(D::Stop) };
            let block = blocks[i];
            at += 1;
            let left = in_block.entry(block).or_default();
            if wanted.contains(&i) {
                *left -= 1;
                match pump(reader, i, out) {
                    Ok(()) => {}
                    Err(Problem::Stopped(e)) => {
                        stopped = Some(e);
                        return Ok(D::Stop);
                    }
                    Err(Problem::Io(e)) => return Err(e.into()),
                    Err(p) => return Err(sevenz_rust2::Error::Other(p.say().into())),
                }
            }
            if *left == 0 && block.is_some() {
                at = ends[&block];
                return Ok(D::SkipBlock);
            }
            Ok(D::Continue)
        });
        match (stopped, done) {
            (Some(e), _) => Err(Problem::Stopped(e)),
            (None, Err(e)) => Err(problem(e)),
            (None, Ok(())) => Ok(()),
        }
    }
}

/// Hands on everything a reader has.
fn pump(from: &mut dyn Read, item: usize, out: &mut dyn Out) -> Result<(), Problem> {
    if !out.begin(item).map_err(Problem::Stopped)? {
        return Ok(());
    }
    let mut buf = vec![0u8; 256 << 10];
    loop {
        match from.read(&mut buf) {
            Ok(0) => return out.end().map_err(Problem::Stopped),
            Ok(n) => out.data(&buf[..n]).map_err(Problem::Stopped)?,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) if e.raw_os_error().is_some() => return Err(Problem::Io(e)),
            Err(e) => return out.failed(item, &Problem::Broken(e.to_string()).say()).map_err(Problem::Stopped),
        }
    }
}

struct RarSink<'a> {
    out: &'a mut dyn Out,
    wanted: &'a HashSet<usize>,
    next: usize,
    open: bool,
    stopped: Option<io::Error>,
}

impl RarSink<'_> {
    /// What the other side said goes to whoever asked; the library only hears that it's to stop.
    fn heard<T>(&mut self, r: io::Result<T>) -> io::Result<T> {
        r.map_err(|e| {
            self.stopped = Some(e);
            io::ErrorKind::Other.into()
        })
    }
}

impl rarchive::Sink for RarSink<'_> {
    fn begin(&mut self, _: &rarchive::Entry) -> io::Result<bool> {
        let i = self.next;
        self.next += 1;
        self.open = false;
        if self.wanted.contains(&i) {
            let r = self.out.begin(i);
            self.open = self.heard(r)?;
        }
        Ok(self.open)
    }
    fn data(&mut self, bytes: &[u8]) -> io::Result<()> {
        if !self.open && !bytes.is_empty() {
            return Ok(());
        }
        let r = self.out.data(bytes);
        self.heard(r)
    }
    fn end(&mut self, _: &rarchive::Entry) -> io::Result<()> {
        if !std::mem::take(&mut self.open) {
            return Ok(());
        }
        let r = self.out.end();
        self.heard(r)
    }
}

/// The time of the last change in seconds since 1970 (id 0x5455) or as Windows counts (0x000a), which say it exactly.
fn unix_time(extra: &[u8]) -> Option<u64> {
    let mut rest = extra;
    let mut found = None;
    while let [a, b, c, d, more @ ..] = rest {
        let (id, len) = (u16::from_le_bytes([*a, *b]), u16::from_le_bytes([*c, *d]) as usize);
        let field = more.get(..len)?;
        match id {
            0x000a => {
                // four bytes kept free, then the times as attribute 1, 24 bytes long
                if let Some(t) = field.get(8..16).filter(|_| field.get(4..8) == Some(&[1, 0, 24, 0])) {
                    return Some(u64::from_le_bytes(t.try_into().ok()?));
                }
            }
            0x5455 if field.first().is_some_and(|f| f & 1 == 1) => {
                let secs = i32::from_le_bytes(field.get(1..5)?.try_into().ok()?);
                found = Some(crate::fscommon::unix_secs_to_filetime(secs.into(), 0));
            }
            _ => {}
        }
        rest = &more[len..];
    }
    found
}

/// What's in each folder, with the folders no item stands for.
fn tree(items: &[Found]) -> HashMap<String, Vec<(String, Option<usize>)>> {
    let mut out: HashMap<String, Vec<(String, Option<usize>)>> = HashMap::from([(String::new(), Vec::new())]);
    let mut place: HashMap<String, usize> = HashMap::new();
    for (i, f) in items.iter().enumerate().filter(|(_, f)| !f.path.is_empty()) {
        // the folders on the way to it, from the top
        let ways = f.path.match_indices('/').map(|(at, _)| (&f.path[..at], None)).chain([(f.path.as_str(), Some(i))]);
        for (way, item) in ways {
            let (parent, name) = way.rsplit_once('/').unwrap_or(("", way));
            let in_parent = out.entry(parent.to_string()).or_default();
            match place.get(way) {
                // named after all, or a second one of that name, which is the one that counts
                Some(&at) if item.is_some() => in_parent[at].1 = item,
                Some(_) => {}
                None => {
                    place.insert(way.to_string(), in_parent.len());
                    in_parent.push((name.to_string(), item));
                }
            }
            if item.is_none_or(|i| items[i].dir) {
                out.entry(way.to_string()).or_default();
            }
        }
    }
    out
}

fn as_entry(name: &str, f: Option<&Found>) -> Entry {
    let name: Arc<str> = name.into();
    let dir = f.is_none_or(|f| f.dir);
    Entry {
        lower: lower_of(&name),
        name,
        is_dir: dir,
        size: f.filter(|_| !dir).map_or(0, |f| f.size),
        mtime: f.map_or(0, |f| f.mtime),
        ctime: 0,
        atime: 0,
        attrs: if dir { A_DIR } else { 0 },
        raw: None,
    }
}

/// What's in an archive, or a folder in one, as any folder is listed.
pub fn list(file: &Path, inside: &str) -> Result<Vec<Entry>, FolderError> {
    let a = open(file).map_err(|p| {
        let kind = match &p {
            Problem::Password { .. } => FailKind::Password,
            Problem::Io(e) if e.kind() == io::ErrorKind::PermissionDenied => FailKind::AccessDenied,
            Problem::Io(e) if e.kind() == io::ErrorKind::NotFound => FailKind::NotFound,
            _ => FailKind::Other,
        };
        FolderError::new(kind, p.say())
    })?;
    let names = a.names(inside).ok_or_else(|| FolderError::new(FailKind::NotFound, tr("There's no such folder in the archive")))?;
    Ok(names.iter().map(|(n, i)| as_entry(n, i.map(|i| &a.items[i]))).collect())
}

/// The same for the search and the counting of folder sizes.
pub fn each(file: &Path, inside: &str, mut f: impl FnMut(RawEntry)) -> bool {
    let Ok(a) = open(file) else { return false };
    let Some(names) = a.names(inside) else { return false };
    for (n, i) in names {
        let e = as_entry(n, i.map(|i| &a.items[i]));
        f(RawEntry { name: n.as_str().into(), attrs: e.attrs, size: e.size, mtime: e.mtime, raw: None });
    }
    true
}

pub fn stat(file: &Path, inside: &str) -> Option<Entry> {
    let f = open(file).ok()?.found(inside)?;
    let name = f.path.rsplit('/').next().unwrap_or_default().to_string();
    Some(as_entry(&name, Some(&f)))
}

// ---------------------------------------------------------------- a file to open or look at

/// Where files go that are opened out of an archive.
pub fn temp_root() -> PathBuf {
    std::env::temp_dir().join("daleris-open")
}

/// Something in an archive as a file of its own, for a program to open or the preview to show. It's a copy: read-only,
/// as what's changed in it wouldn't go back into the archive.
pub fn to_temp(path: &Path) -> Result<PathBuf, Problem> {
    let (file, inside) = of(path).filter(|(_, i)| !i.is_empty()).ok_or_else(|| Problem::Io(io::ErrorKind::NotFound.into()))?;
    let a = open(&file)?;
    let i = a.items.iter().rposition(|f| f.path == inside && !f.dir).ok_or_else(|| Problem::Io(io::ErrorKind::NotFound.into()))?;
    a.check(&[i])?;
    let key = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (&file, a.stamp).hash(&mut h);
        h.finish()
    };
    let to = inside.split('/').fold(temp_root().join(format!("{key:016x}")), |p, part| p.join(part));
    if std::fs::metadata(&to).is_ok_and(|m| m.len() == a.items[i].size) {
        return Ok(to);
    }
    let dir = to.parent().unwrap_or(&to);
    private_dir(dir).map_err(Problem::Io)?;
    let part = dir.join(format!(".part-{}-{key:x}-{i}", std::process::id()));
    struct One {
        file: File,
        why: Option<String>,
    }
    impl Out for One {
        fn begin(&mut self, _: usize) -> io::Result<bool> {
            Ok(true)
        }
        fn data(&mut self, bytes: &[u8]) -> io::Result<()> {
            self.file.write_all(bytes)
        }
        fn end(&mut self) -> io::Result<()> {
            Ok(())
        }
        fn failed(&mut self, _: usize, why: &str) -> io::Result<()> {
            self.why = Some(why.into());
            Ok(())
        }
    }
    let mut one = One { file: File::create(&part).map_err(Problem::Io)?, why: None };
    let read = a.extract(&HashSet::from([i]), &mut one).and_then(|()| one.why.take().map_or(Ok(()), |w| Err(Problem::Broken(w))));
    let done = read.and_then(|()| {
        from_elsewhere(&file).inspect(|z| mark(&part, z));
        let mut p = one.file.metadata().map_err(Problem::Io)?.permissions();
        drop(one);
        p.set_readonly(true);
        std::fs::set_permissions(&part, p).map_err(Problem::Io)?;
        std::fs::rename(&part, &to).map_err(Problem::Io)
    });
    if let Err(e) = done {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    Ok(to)
}

/// A folder only this person can look into, as the temporary folder can be everybody's.
pub fn private_dir(dir: &Path) -> io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)
}

/// Clears away what was opened out of archives more than a day ago.
pub fn clear_temp() {
    let old = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().unwrap_or_default() > Duration::from_secs(86_400));
    fn writable(dir: &Path) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => writable(&e.path()),
                #[cfg(windows)]
                Ok(t) if t.is_file() => {
                    // Windows doesn't delete a read-only file
                    if let Ok(mut p) = e.metadata().map(|m| m.permissions()) {
                        #[allow(clippy::permissions_set_readonly_false)]
                        p.set_readonly(false);
                        let _ = std::fs::set_permissions(e.path(), p);
                    }
                }
                _ => {}
            }
        }
    }
    for d in std::fs::read_dir(temp_root()).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| old(p)) {
        writable(&d);
        let _ = std::fs::remove_dir_all(d);
    }
}

/// The note Windows keeps with a file that came from the internet. What's in an archive came the same way, and Windows
/// has to know before it runs it.
pub fn from_elsewhere(file: &Path) -> Option<Vec<u8>> {
    if !cfg!(windows) {
        return None;
    }
    let mut p = file.as_os_str().to_os_string();
    p.push(":Zone.Identifier"); // i18n-ignore: a stream's name
    std::fs::read(p).ok().filter(|z| z.len() < 64 << 10)
}

pub fn mark(file: &Path, zone: &[u8]) {
    let mut p = file.as_os_str().to_os_string();
    p.push(":Zone.Identifier"); // i18n-ignore: a stream's name
    let _ = std::fs::write(p, zone);
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("daleris-archive-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A ZIP with these names and contents; a name that ends in `/` is a folder.
    pub fn zip_of(at: &Path, files: &[(&str, &str)], password: Option<&str>) {
        let mut z = zip::ZipWriter::new(File::create(at).unwrap());
        for (name, text) in files {
            let mut o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            if let Some(p) = password {
                o = o.with_aes_encryption(zip::AesMode::Aes256, p);
            }
            if name.ends_with('/') {
                z.add_directory(*name, o).unwrap();
            } else {
                z.start_file(*name, o).unwrap();
                z.write_all(text.as_bytes()).unwrap();
            }
        }
        z.finish().unwrap();
    }

    #[derive(Default)]
    struct All(Vec<(usize, String)>);
    impl Out for All {
        fn begin(&mut self, i: usize) -> io::Result<bool> {
            self.0.push((i, String::new()));
            Ok(true)
        }
        fn data(&mut self, b: &[u8]) -> io::Result<()> {
            self.0.last_mut().unwrap().1.extend(b.iter().map(|&c| c as char));
            Ok(())
        }
        fn end(&mut self) -> io::Result<()> {
            Ok(())
        }
        fn failed(&mut self, _: usize, why: &str) -> io::Result<()> {
            panic!("{why}")
        }
    }

    #[test]
    fn names_stay_inside() {
        assert_eq!(clean("a//./b/c.txt", false).as_deref(), Some("a/b/c.txt"));
        assert_eq!((clean("../x", false), clean("a/../../x", false), clean("..\\x", true), clean("/", false)), (None, None, None, None));
        assert_eq!(clean("/etc/passwd", false).as_deref(), Some("etc/passwd"));
        for (bad, good) in [("C:x", "C_x"), ("a.", "a_"), ("nul.txt", "_nul.txt"), ("COM1", "_COM1"), ("com10", "com10"), ("a?b*", "a_b_"), ("ok.txt", "ok.txt")] {
            assert_eq!(for_windows(bad), good);
        }
    }

    #[test]
    fn a_path_leads_into_an_archive() {
        let d = scratch("path");
        std::fs::create_dir(d.join("folder.zip")).unwrap();
        zip_of(&d.join("a.ZIP"), &[("in/x.txt", "1")], None);
        assert_eq!(of(&d.join("a.ZIP")), Some((d.join("a.ZIP"), String::new())));
        assert_eq!(of(&d.join("a.ZIP/in/x.txt")), Some((d.join("a.ZIP"), "in/x.txt".into())));
        assert_eq!(of(&d.join("folder.zip/x")), None, "a folder that's only called like one");
        assert_eq!((stem("b.tar.gz"), stem("b.gz"), stem(".zip"), is_name("x.docx")), ("b", "b.gz", ".zip", false));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn lists_folders_that_only_names_imply() {
        let d = scratch("list");
        let z = d.join("a.zip");
        zip_of(&z, &[("top.txt", "1"), ("deep/er/x.txt", "22"), ("empty/", ""), ("../out.txt", "no")], None);
        let names = |inside: &str| list(&z, inside).map(|v| v.iter().map(|e| format!("{}{}", e.name, if e.is_dir { "/" } else { "" })).collect::<Vec<_>>());
        assert_eq!(names("").unwrap(), ["top.txt", "deep/", "empty/"], "and nothing that leads out");
        assert_eq!((names("deep").unwrap(), names("deep/er").unwrap(), names("empty").unwrap()), (vec!["er/".to_string()], vec!["x.txt".to_string()], vec![]));
        assert!(names("top.txt").is_err() && names("none").is_err());
        assert_eq!(stat(&z, "deep/er/x.txt").map(|e| (e.size, e.is_dir)), Some((2, false)));
        assert!(stat(&z, "deep").is_some_and(|e| e.is_dir));
        // written just now, in local time or not
        let age = crate::util::now_filetime().abs_diff(stat(&z, "top.txt").unwrap().mtime);
        assert!(age < 26 * 3600 * 10_000_000 || stat(&z, "top.txt").unwrap().mtime < 132_000_000_000_000_000, "{age}");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_password_is_asked_for_and_checked() {
        let d = scratch("password");
        let z = d.join("a.zip");
        zip_of(&z, &[("x.txt", "secret")], Some("right"));
        assert!(matches!(open(&z).unwrap().check(&[0]), Err(Problem::Password { wrong: false })));
        set_password(&z, "wrong");
        assert!(matches!(to_temp(&z.join("x.txt")), Err(Problem::Password { wrong: true })));
        set_password(&z, "right");
        let t = to_temp(&z.join("x.txt")).map_err(|p| p.say()).unwrap();
        assert_eq!(std::fs::read_to_string(&t).unwrap(), "secret");
        assert!(std::fs::metadata(&t).unwrap().permissions().readonly());
        assert_eq!(to_temp(&z.join("x.txt")).map_err(|p| p.say()).unwrap(), t, "not taken out twice");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_zip_locked_in_an_old_code_page_opens() {
        let bytes = |w: &str| in_code_pages(w);
        assert_eq!(bytes("abc"), [b"abc".to_vec()]);
        assert_eq!(bytes("wört ß"), ["wört ß".as_bytes().to_vec(), b"w\x94rt \xe1".to_vec(), b"w\xf6rt \xdf".to_vec()]);
        assert_eq!(bytes("ø€"), ["ø€".as_bytes().to_vec(), b"\xf8\x80".to_vec()], "the euro is in Windows's only");
        assert_eq!(bytes("ø\u{a0}"), ["ø\u{a0}".as_bytes().to_vec(), b"\x9b\xff".to_vec(), b"\xf8\xa0".to_vec()], "each page has all of its 128");
        assert_eq!(bytes("дом").len(), 1);
        let d = scratch("pages");
        for (i, word) in [&b"w\x94rt"[..], b"w\xf6rt", "wört".as_bytes()].into_iter().enumerate() {
            let z = d.join(format!("{i}.zip"));
            let mut w = zip::ZipWriter::new(File::create(&z).unwrap());
            w.start_file("x.txt", zip::write::SimpleFileOptions::default().with_aes_encryption_bytes(zip::AesMode::Aes256, word)).unwrap();
            w.write_all(b"secret").unwrap();
            w.finish().unwrap();
            set_password(&z, "wört!");
            assert!(matches!(to_temp(&z.join("x.txt")), Err(Problem::Password { wrong: true })), "{i}");
            set_password(&z, "wört");
            let t = to_temp(&z.join("x.txt")).map_err(|p| p.say()).unwrap();
            assert_eq!(std::fs::read_to_string(t).unwrap(), "secret", "{i}");
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn reads_tar_in_every_packing_and_7z() {
        let d = scratch("formats");
        let mut t = tar::Builder::new(Vec::new());
        for (name, text) in [("a/one.txt", "one"), ("b.txt", "two")] {
            let mut h = tar::Header::new_gnu();
            h.set_size(text.len() as u64);
            h.set_mode(0o755);
            h.set_mtime(1_700_000_000);
            h.set_cksum();
            t.append_data(&mut h, name, text.as_bytes()).unwrap();
        }
        let plain = t.into_inner().unwrap();
        std::fs::write(d.join("x.tar"), &plain).unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&plain).unwrap();
        std::fs::write(d.join("x.tgz"), gz.finish().unwrap()).unwrap();
        let mut bz = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
        bz.write_all(&plain).unwrap();
        std::fs::write(d.join("x.tar.bz2"), bz.finish().unwrap()).unwrap();
        std::fs::write(d.join("x.tar.zst"), zstd::encode_all(&plain[..], 1).unwrap()).unwrap();
        std::fs::create_dir_all(d.join("src/a")).unwrap();
        std::fs::write(d.join("src/a/one.txt"), "one").unwrap();
        std::fs::write(d.join("src/b.txt"), "two").unwrap();
        for name in ["x.tar", "x.tgz", "x.tar.bz2", "x.tar.zst"] {
            let a = open(&d.join(name)).map_err(|p| p.say()).unwrap();
            assert_eq!(a.items[0].mtime, crate::fscommon::unix_secs_to_filetime(1_700_000_000, 0));
            let mut all = All::default();
            a.extract(&HashSet::from([0, 1]), &mut all).map_err(|p| p.say()).unwrap();
            assert_eq!(all.0, [(0, "one".to_string()), (1, "two".to_string())], "{name}");
            let mut last = All::default();
            a.extract(&HashSet::from([1]), &mut last).map_err(|p| p.say()).unwrap();
            assert_eq!(last.0, [(1, "two".to_string())], "{name}");
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn reads_7z_in_blocks_and_locked() {
        use sevenz_rust2::{encoder_options::AesEncoderOptions, ArchiveEntry, ArchiveWriter, EncoderMethod, SourceReader};
        let d = scratch("7z");
        let write = |name: &str, locked: bool| {
            let mut w = ArchiveWriter::create(d.join(name)).unwrap();
            if locked {
                w.set_content_methods(vec![AesEncoderOptions::new("right".into()).into(), EncoderMethod::LZMA2.into()]);
                w.set_encrypt_header(true);
            }
            // one block with three in it, an empty one, and one in a block of its own
            let three = ["a/1.txt", "a/2.txt", "a/3.txt"].map(|n| ArchiveEntry::new_file(n)).to_vec();
            w.push_archive_entries(three, vec![SourceReader::new(&b"one"[..]), SourceReader::new(&b"two"[..]), SourceReader::new(&b"three"[..])]).unwrap();
            w.push_archive_entry::<&[u8]>(ArchiveEntry::new_file("empty.txt"), Some(&b""[..])).unwrap();
            w.push_archive_entry(ArchiveEntry::new_file("last.txt"), Some(&b"last"[..])).unwrap();
            w.finish().unwrap();
        };
        write("x.7z", false);
        write("locked.7z", true);
        assert!(list(&d.join("locked.7z"), "").is_err_and(|e| e.kind == FailKind::Password));
        set_password(&d.join("locked.7z"), "wrong");
        assert!(list(&d.join("locked.7z"), "").is_err_and(|e| e.kind == FailKind::Password));
        set_password(&d.join("locked.7z"), "right");
        for name in ["x.7z", "locked.7z"] {
            let a = open(&d.join(name)).map_err(|p| p.say()).unwrap();
            let number = |n: &str| a.items.iter().position(|f| f.path == n).unwrap();
            for wanted in [vec!["a/2.txt"], vec!["last.txt"], vec!["a/1.txt", "empty.txt", "last.txt"], vec!["a/1.txt", "a/2.txt", "a/3.txt", "empty.txt", "last.txt"]] {
                let mut all = All::default();
                a.extract(&wanted.iter().map(|n| number(n)).collect(), &mut all).map_err(|p| p.say()).unwrap();
                let mut got: Vec<(&str, &str)> = all.0.iter().map(|(i, t)| (a.items[*i].path.as_str(), t.as_str())).collect();
                got.sort_unstable();
                let text = |n: &str| match n { "a/1.txt" => "one", "a/2.txt" => "two", "a/3.txt" => "three", "last.txt" => "last", _ => "" };
                assert_eq!(got, wanted.iter().map(|n| (*n, text(n))).collect::<Vec<_>>(), "{name}");
            }
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn reads_rar_old_and_new() {
        let d = scratch("rar");
        for (name, bytes) in [("old.rar", &include_bytes!("testdata/rar4.rar")[..]), ("new.rar", &include_bytes!("testdata/rar5-solid.rar")[..])] {
            std::fs::write(d.join(name), bytes).unwrap();
            let a = open(&d.join(name)).map_err(|p| p.say()).unwrap();
            let files: Vec<usize> = (0..a.items.len()).filter(|&i| !a.items[i].dir && a.items[i].link.is_none()).collect();
            assert!(files.len() > 1, "{:?}", a.items);
            let read = |wanted: &[usize]| {
                let mut all = All::default();
                a.extract(&wanted.iter().copied().collect(), &mut all).map_err(|p| p.say()).unwrap();
                all.0
            };
            let whole = read(&files);
            assert_eq!(whole.iter().map(|w| w.0).collect::<Vec<_>>(), files);
            for (i, text) in &whole {
                assert_eq!(text.chars().count() as u64, a.items[*i].size, "{:?}", a.items[*i]);
                assert!(a.items[*i].mtime > 0);
            }
            // the last alone, which in a solid one needs all before it unpacked
            assert_eq!(read(&files[files.len() - 1..]), whole[whole.len() - 1..]);
        }
        std::fs::write(d.join("bad.rar"), "nothing").unwrap();
        assert!(list(&d.join("bad.rar"), "").is_err());
        let _ = std::fs::remove_dir_all(d);
    }
}
