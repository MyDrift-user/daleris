//! Torrents: what a magnet link or a .torrent file says, and their part of `daleris --downloads`. librqbit speaks the
//! protocol. What it's told and where files go is decided here, as everything in a torrent was made up by somebody.
//!
//! The library's threads only exist in that process, and only while a torrent is on: see `Swarm`.

use std::collections::{HashMap, HashSet};
use std::io::{Error, ErrorKind};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};
use std::time::{Duration, Instant};

use librqbit::storage::{filesystem::FilesystemStorageFactory, BoxStorageFactory, StorageFactory, StorageFactoryExt, TorrentStorage};
use librqbit::{api::TorrentIdOrHash, AddTorrent, AddTorrentOptions, AddTorrentResponse, DhtSessionConfig, ListenerMode, ListenerOptions, ManagedTorrent, ManagedTorrentShared, ManagedTorrentState, Session, SessionOptions, SessionPersistenceConfig, TorrentMetadata, TorrentStatsState};

use crate::download::{write, Go, Now, State, Want};
use crate::fetch::{clean_name, folder_for, mark, numbered, percent, End, Hold, Limit, Rules};
use crate::i18n::tr;

/// What a torrent says about itself is a few MB at most, also with a hundred thousand files in it.
pub const MOST_DETAILS: usize = 16 << 20;
/// What's asked for from others comes in blocks of this size, so a limit below it would never let one through.
const BLOCK: u64 = 16 << 10;
/// Files open at once: systems allow a program a few hundred.
const MOST_OPEN: usize = 128;
/// Beside a torrent that was put safely on the disk before the process ended: what's noted about its pieces is true.
const CLEAN: &str = "clean";

/// What happens once everything is there, as the setting says it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Share {
    #[default]
    Off,
    /// until as much was given as was taken
    Even,
    Always,
}

pub const SHARES: [(Share, &str); 3] = [(Share::Off, "off"), (Share::Even, "ratio"), (Share::Always, "always")];

/// What the person set for torrents.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Set {
    pub share: Share,
    /// bytes a second given to others, 0 for no limit
    pub up: u64,
    /// whether the router is asked to let others in
    pub upnp: bool,
}

// ---------------------------------------------------------------- magnet links

/// What's used of a magnet link.
#[derive(Debug, PartialEq)]
pub struct Magnet {
    /// 40 digits
    pub hash: String,
    pub name: String,
    trackers: Vec<String>,
}

/// Reads a magnet link. Only what's named here is passed on: the library believes the rest, such as a range of files
/// that would fill the memory.
pub fn magnet(url: &str) -> Option<Magnet> {
    const START: &str = "magnet:?";
    if url.len() > 64 << 10 || url.chars().any(|c| c.is_control() || c == ' ') || !url.get(..START.len())?.eq_ignore_ascii_case(START) {
        return None;
    }
    let text = |v: &str| String::from_utf8_lossy(&percent(&v.replace('+', " "))).into_owned();
    let mut m = Magnet { hash: String::new(), name: String::new(), trackers: Vec::new() };
    for (k, v) in url[START.len()..].split('&').filter_map(|p| p.split_once('=')) {
        match k.split('.').next().unwrap_or(k) {
            "xt" => {
                let v = text(v);
                if let Some(h) = v.get(..9).filter(|s| s.eq_ignore_ascii_case("urn:btih:")).and_then(|_| hash(&v[9..])) {
                    m.hash = h;
                }
            }
            "dn" => m.name = text(v),
            // each is asked over the network, never anything else
            "tr" => {
                let t = text(v);
                if ["http://", "https://", "udp://"].iter().any(|s| t.starts_with(s)) && m.trackers.len() < 64 {
                    m.trackers.push(t);
                }
            }
            _ => {}
        }
    }
    (!m.hash.is_empty()).then_some(m)
}

/// The 20 bytes that name a torrent, as 40 digits: some write them so, some as 32 letters.
fn hash(s: &str) -> Option<String> {
    if s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some(s.to_ascii_lowercase());
    }
    if s.len() != 32 {
        return None;
    }
    let (mut bits, mut have, mut out) = (0u32, 0, String::new());
    for c in s.bytes() {
        bits = bits << 5 | b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".iter().position(|l| *l == c.to_ascii_uppercase())? as u32;
        have += 5;
        if have >= 8 {
            have -= 8;
            out += &format!("{:02x}", bits >> have & 0xff);
        }
    }
    Some(out)
}

fn coded(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// A link that only names the torrent: the addresses of its trackers can hold a key that's somebody's own.
pub fn bare(hash: &str, name: &str) -> String {
    let name = if name.is_empty() { String::new() } else { format!("&dn={}", coded(name)) };
    format!("magnet:?xt=urn:btih:{hash}{name}")
}

impl Magnet {
    fn link(&self) -> String {
        self.trackers.iter().fold(bare(&self.hash, ""), |l, t| l + "&tr=" + &coded(t))
    }
}

/// Whether an address looks like it leads to a .torrent file.
pub fn leads_to_one(url: &str) -> bool {
    crate::download::is_web(url) && url.split(['?', '#']).next().is_some_and(|p| p.to_ascii_lowercase().ends_with(".torrent"))
}

// ---------------------------------------------------------------- what's in a torrent

#[derive(Clone, Debug, PartialEq)]
pub struct Details {
    pub hash: String,
    /// safe as a name of a file or folder
    pub name: String,
    /// a single file rather than a folder of them
    pub one: bool,
    pub private: bool,
    pub files: Vec<Item>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// below the torrent's folder; safe names only, and no two the same
    pub path: PathBuf,
    pub size: u64,
    /// not one that only fills a gap, nor a link to somewhere, neither of which is ever written
    pub real: bool,
}

/// What's in a .torrent file, None for one that isn't right. The library divides by what it reads and counts on lists
/// being as long as they should, so that's looked at first.
pub fn details(bytes: &[u8]) -> Option<Details> {
    if bytes.len() > MOST_DETAILS {
        return None;
    }
    let meta = librqbit::torrent_from_bytes(bytes).ok()?;
    let hash = meta.info_hash.as_string();
    let info = meta.info.data;
    let sizes: Vec<u64> = match (info.length, &info.files) {
        (Some(n), None) => vec![n],
        (None, Some(f)) if f.iter().all(|f| (1..=64).contains(&f.path.len())) => f.iter().map(|f| f.length).collect(),
        _ => return None,
    };
    let total = sizes.iter().try_fold(0u64, |a, b| a.checked_add(*b)).filter(|t| (1..1 << 45).contains(t))?;
    let piece = u64::from(info.piece_length);
    let pieces: &[u8] = info.pieces.as_ref();
    // some have one too many
    if !(1..=1 << 28).contains(&piece) || (pieces.len() as u64) < total.div_ceil(piece) * 20 {
        return None;
    }
    let one = info.length.is_some();
    let info = info.validate().ok()?;
    let name = clean_name(&info.name().unwrap_or_default());
    let mut free = Free::default();
    let files = info
        .iter_file_details()
        .map(|f| {
            let a = f.attrs();
            let real = !a.padding && !a.symlink;
            let path = if one || !real { PathBuf::from(&name) } else { free.place(&f.filename.to_vec()) };
            Item { path, size: f.len, real }
        })
        .collect::<Vec<_>>();
    files.iter().any(|f| f.real).then(|| Details { hash, name, one, private: info.info().private, files })
}

/// Gives each file a safe place. Two names can be the same once they're safe, or on a system that doesn't tell `A` from
/// `a`: the second gets a number.
#[derive(Default)]
struct Free {
    /// how often each place was wanted, in lower case
    taken: HashMap<String, usize>,
    /// where a folder went, by its names in the torrent
    folders: HashMap<Vec<String>, PathBuf>,
}

impl Free {
    fn place(&mut self, parts: &[String]) -> PathBuf {
        let mut at = PathBuf::new();
        for n in 1..parts.len() {
            at = match self.folders.get(&parts[..n]) {
                Some(p) => p.clone(),
                None => {
                    let p = self.free(&at, &clean_name(&parts[n - 1]));
                    self.folders.insert(parts[..n].to_vec(), p.clone());
                    p
                }
            };
        }
        self.free(&at, &clean_name(parts.last().map_or("", String::as_str)))
    }

    fn free(&mut self, folder: &Path, name: &str) -> PathBuf {
        let key = |p: &Path| p.to_string_lossy().to_lowercase();
        let first = key(&folder.join(name));
        loop {
            let n = self.taken.entry(first.clone()).or_default();
            let p = numbered(folder, name, *n);
            *n += 1;
            if *n == 1 {
                return p;
            }
            // the name with a number can be taken as well
            if let std::collections::hash_map::Entry::Vacant(e) = self.taken.entry(key(&p)) {
                e.insert(1);
                return p;
            }
        }
    }
}

/// Which files are wanted, from what `Want::pick` says.
pub fn picked(pick: &str, n: usize) -> Vec<bool> {
    let mut v = vec![false; n];
    for r in pick.split(',') {
        let (a, b) = r.split_once('-').unwrap_or((r, r));
        if let (Ok(a), Ok(b)) = (a.parse::<usize>(), b.parse::<usize>()) {
            (a..=b.min(n.saturating_sub(1))).filter(|i| *i < n).for_each(|i| v[i] = true);
        }
    }
    if v.contains(&true) { v } else { vec![true; n] }
}

/// The other way around.
pub fn pick_text(v: &[bool]) -> String {
    if v.iter().all(|p| *p) {
        return String::new();
    }
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < v.len() {
        let end = (i..v.len()).find(|k| !v[*k]).unwrap_or(v.len());
        match end - i {
            0 => {}
            1 => out.push(i.to_string()),
            _ => out.push(format!("{i}-{}", end - 1)),
        }
        i = end + 1;
    }
    out.join(",")
}

// ---------------------------------------------------------------- where its files are

/// A torrent's files on the disk. The library would write them under the names in the torrent.
struct Disk {
    one: bool,
    files: Vec<Item>,
    picked: Vec<bool>,
    /// what comes along of files that aren't wanted, as a piece can hold the end of one and the start of the next
    spare: PathBuf,
    place: RwLock<Place>,
    /// files opened since they were last all closed
    open: AtomicUsize,
    /// everything is there: from now on they're the person's, and only read
    whole: AtomicBool,
    limit: Arc<Limit>,
}

struct Place {
    /// the file, or the folder of all of them
    root: PathBuf,
    files: Vec<OnceLock<std::fs::File>>,
}

impl Place {
    fn new(root: PathBuf, n: usize) -> Place {
        Place { root, files: (0..n).map(|_| OnceLock::new()).collect() }
    }
}

impl Disk {
    fn path(&self, root: &Path, i: usize) -> PathBuf {
        match (self.picked[i], self.one) {
            (true, true) => root.to_path_buf(),
            (true, false) => root.join(&self.files[i].path),
            (false, _) => self.spare.join(i.to_string()),
        }
    }

    fn with<T>(&self, i: usize, writes: bool, job: impl FnOnce(&std::fs::File) -> std::io::Result<T>) -> std::io::Result<T> {
        if !self.files.get(i).is_some_and(|f| f.real) || writes && self.whole.load(Relaxed) {
            return Err(ErrorKind::PermissionDenied.into());
        }
        if self.open.load(Relaxed) >= MOST_OPEN {
            let mut p = self.place.write().unwrap_or_else(PoisonError::into_inner);
            *p = Place::new(std::mem::take(&mut p.root), self.files.len());
            self.open.store(0, Relaxed);
        }
        let p = self.place.read().unwrap_or_else(PoisonError::into_inner);
        let f = match p.files[i].get() {
            Some(f) => f,
            None => {
                let path = self.path(&p.root, i);
                if let Some(d) = path.parent().filter(|_| writes) {
                    std::fs::create_dir_all(d)?;
                }
                let mut o = std::fs::OpenOptions::new();
                let f = o.read(true).write(!self.whole.load(Relaxed)).create(writes).truncate(false).open(&path)?;
                if writes {
                    crate::fetch::sparse(&f);
                }
                self.open.fetch_add(1, Relaxed);
                p.files[i].get_or_init(|| f)
            }
        };
        job(f)
    }

    fn sync(&self) -> std::io::Result<()> {
        (0..self.files.len()).filter(|i| self.files[*i].real && self.picked[*i]).try_for_each(|i| match self.with(i, false, |f| f.sync_all()) {
            // not begun yet
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            r => r,
        })
    }

    /// Gives the finished file or folder its name, with a number where somebody has put one of that name meanwhile.
    fn name(&self, file: &Path) -> std::io::Result<PathBuf> {
        let mut p = self.place.write().unwrap_or_else(PoisonError::into_inner);
        // Windows moves no folder with an open file in it
        *p = Place::new(std::mem::take(&mut p.root), self.files.len());
        self.open.store(0, Relaxed);
        let (folder, name) = (file.parent().unwrap_or(Path::new("")), file.file_name().unwrap_or_default().to_string_lossy());
        for n in 0..10_000 {
            let to = place_of(folder, &name, n, self.one);
            match crate::fileops::rename_no_replace(&p.root, &to) {
                Ok(()) => {
                    p.root = to.clone();
                    self.whole.store(true, Relaxed);
                    return Ok(to);
                }
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Err(ErrorKind::AlreadyExists.into())
    }
}

fn place_of(folder: &Path, name: &str, n: usize, one: bool) -> PathBuf {
    // a folder's name has no ending the number would have to go before
    if one || n == 0 { numbered(folder, name, n) } else { folder.join(format!("{name} ({})", n + 1)) }
}

/// The name it will have, and what's written until then.
fn claim(folder: &Path, name: &str, one: bool) -> std::io::Result<(PathBuf, PathBuf)> {
    if one {
        return crate::fetch::claim(folder, name).map(|(file, part, _)| (file, part));
    }
    for n in 0..10_000 {
        let file = place_of(folder, name, n, one);
        let mut part = file.clone().into_os_string();
        part.push(".part"); // i18n-ignore: a file's ending
        if file.symlink_metadata().is_err() {
            match std::fs::create_dir(&part) {
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                r => return r.map(|()| (file, part.into())),
            }
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

struct Store(Arc<Disk>);

impl StorageFactory for Store {
    type Storage = Store;

    fn create(&self, _: &ManagedTorrentShared, _: &TorrentMetadata) -> anyhow::Result<Store> {
        Ok(Store(self.0.clone()))
    }

    /// The library only notes which pieces are there for files on a disk, which these are.
    fn is_type_id(&self, id: std::any::TypeId) -> bool {
        id == std::any::TypeId::of::<FilesystemStorageFactory>()
    }

    fn clone_box(&self) -> BoxStorageFactory {
        Store(self.0.clone()).boxed()
    }
}

impl TorrentStorage for Store {
    fn init(&mut self, _: &ManagedTorrentShared, _: &TorrentMetadata) -> anyhow::Result<()> {
        Ok(())
    }

    fn pread_exact(&self, i: usize, at: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        Ok(self.0.with(i, false, |f| read_at(f, at, buf))?)
    }

    fn pwrite_all(&self, i: usize, at: u64, buf: &[u8]) -> anyhow::Result<()> {
        self.0.limit.spend(buf.len());
        Ok(self.0.with(i, true, |f| write_at(f, at, buf))?)
    }

    // everything that's deleted is deleted by us, and only what we made
    fn remove_file(&self, _: usize, _: &Path) -> anyhow::Result<()> {
        Ok(())
    }

    fn remove_directory_if_empty(&self, _: &Path) -> anyhow::Result<()> {
        Ok(())
    }

    fn ensure_file_length(&self, i: usize, len: u64) -> anyhow::Result<()> {
        if self.0.whole.load(Relaxed) || !self.0.files[i].real {
            return Ok(());
        }
        Ok(self.0.with(i, true, |f| if f.metadata()?.len() == len { Ok(()) } else { f.set_len(len) })?)
    }

    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        Ok(Box::new(Store(self.0.clone())))
    }
}

#[cfg(unix)]
fn read_at(f: &std::fs::File, at: u64, buf: &mut [u8]) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(f, buf, at)
}

#[cfg(unix)]
fn write_at(f: &std::fs::File, at: u64, buf: &[u8]) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(f, buf, at)
}

#[cfg(windows)]
fn read_at(f: &std::fs::File, mut at: u64, mut buf: &mut [u8]) -> std::io::Result<()> {
    while !buf.is_empty() {
        match std::os::windows::fs::FileExt::seek_read(f, buf, at)? {
            0 => return Err(ErrorKind::UnexpectedEof.into()),
            n => (at, buf) = (at + n as u64, &mut buf[n..]),
        }
    }
    Ok(())
}

#[cfg(windows)]
fn write_at(f: &std::fs::File, mut at: u64, mut buf: &[u8]) -> std::io::Result<()> {
    while !buf.is_empty() {
        match std::os::windows::fs::FileExt::seek_write(f, buf, at)? {
            0 => return Err(ErrorKind::WriteZero.into()),
            n => (at, buf) = (at + n as u64, &buf[n..]),
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- the library

/// Everybody a torrent is exchanged with: the library, its threads and its connections. Made for the first torrent,
/// and gone with the last.
pub struct Swarm {
    rt: Option<tokio::runtime::Runtime>,
    session: Option<Arc<Session>>,
    pub upnp: bool,
    /// where the library notes what's there of each
    dir: PathBuf,
    /// by its hash, whose it is and where its files are
    inside: Mutex<HashMap<String, (String, Arc<Disk>)>>,
    peers: Vec<SocketAddr>,
}

/// How others are found. DALERIS_TEST_PEERS, a test hook, has the addresses of the only ones there are.
struct Around {
    alone: bool,
    /// the first to ask for others, the usual ones when None
    dht: Option<Vec<String>>,
    peers: Vec<SocketAddr>,
}

impl Swarm {
    pub fn new(dir: PathBuf, upnp: bool) -> Result<Swarm, String> {
        let peers = std::env::var("DALERIS_TEST_PEERS").ok();
        let around = Around { alone: peers.is_some(), dht: None, peers: peers.iter().flat_map(|p| p.split(',')).filter_map(|p| p.parse().ok()).collect() };
        Self::with(dir, upnp, around)
    }

    fn with(dir: PathBuf, upnp: bool, around: Around) -> Result<Swarm, String> {
        // what to do is in the download list. Here the library would find torrents of its own to start with
        let _ = std::fs::remove_file(dir.join("session.json"));
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().thread_name("torrents").build().map_err(|e| e.to_string())?;
        let with = |v4: bool| {
            let any: SocketAddr = if v4 { ([0, 0, 0, 0], 0).into() } else { (std::net::Ipv6Addr::UNSPECIFIED, 0).into() };
            let o = SessionOptions {
                dht: (!around.alone || around.dht.is_some()).then(|| DhtSessionConfig { bootstrap_addrs: around.dht.clone(), port: None, persistence: (!around.alone).then(|| librqbit::dht::DhtPersistenceConfig { dump_interval: None, config_filename: Some(dir.join("dht.json")) }) }),
                persistence: Some(SessionPersistenceConfig::Json { folder: Some(dir.clone()) }),
                fastresume: true,
                listen: Some(ListenerOptions { mode: ListenerMode::TcpAndUtp, listen_addr: if around.alone { ([127, 0, 0, 1], 0).into() } else { any }, enable_upnp_port_forwarding: upnp, ipv4_only: v4, ..Default::default() }),
                disable_local_service_discovery: around.alone,
                ipv4_only: v4,
                client_name_and_version: Some(format!("Daleris/{}", crate::update::CURRENT)), // i18n-ignore: a program's name for others
                ..Default::default()
            };
            rt.block_on(Session::new_with_opts(PathBuf::new(), o))
        };
        // a PC without IPv6 can't listen for it
        let session = with(around.alone).or_else(|_| with(true)).map_err(|e| e.root_cause().to_string())?;
        Ok(Swarm { rt: Some(rt), session: Some(session), upnp, dir, inside: Default::default(), peers: around.peers })
    }

    fn rt(&self) -> &tokio::runtime::Runtime {
        self.rt.as_ref().expect("until it's dropped")
    }

    fn session(&self) -> &Arc<Session> {
        self.session.as_ref().expect("until it's dropped")
    }

    /// Bytes a second, 0 for no limit.
    pub fn limit(&self, down: u64, up: u64) {
        let as_limit = |v: u64| std::num::NonZeroU32::new(if v == 0 { 0 } else { v.clamp(BLOCK, u64::from(u32::MAX)) as u32 });
        let l = &self.session().ratelimits;
        // each time it's set there's a second's worth to begin with
        if l.get_download_bps() != as_limit(down) {
            l.set_download_bps(as_limit(down));
        }
        if l.get_upload_bps() != as_limit(up) {
            l.set_upload_bps(as_limit(up));
        }
    }

    /// Asks others what's in the torrent a magnet link names.
    fn look(&self, m: &Magnet, hold: &Hold) -> Result<Vec<u8>, End> {
        let mut why = String::new();
        for _ in 0..5 {
            let o = AddTorrentOptions { list_only: true, output_folder: Some(String::new()), initial_peers: Some(self.peers.clone()), ..Default::default() };
            match self.add(AddTorrent::from_url(m.link()), o, hold)? {
                Some(Ok(AddTorrentResponse::ListOnly(l))) => return Ok(l.torrent_bytes.to_vec()),
                Some(Ok(_)) => break,
                Some(Err(_)) => why = tr("Nobody who has it was found").into(),
                // one of the others said something the library falls over
                None => {}
            }
            crate::fetch::rest_a_while(Duration::from_secs(1), hold)?;
        }
        Err(End::Failed(if why.is_empty() { unreadable() } else { why }))
    }

    /// None when the library fell over what it was given.
    fn add(&self, what: AddTorrent<'_>, o: AddTorrentOptions, hold: &Hold) -> Result<Option<anyhow::Result<AddTorrentResponse>>, End> {
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.rt().block_on(async {
                let mut job = self.session().add_torrent(what, Some(o));
                loop {
                    match tokio::time::timeout(Duration::from_millis(200), &mut job).await {
                        Ok(r) => return Some(r),
                        Err(_) if hold.stop.load(Relaxed) => return None,
                        Err(_) => {}
                    }
                }
            })
        }));
        match done {
            Ok(Some(r)) => Ok(Some(r)),
            Ok(None) => Err(End::Stopped),
            Err(_) => Ok(None),
        }
    }

    fn forget(&self, hash: &str) {
        self.inside.lock().unwrap_or_else(PoisonError::into_inner).remove(hash);
        if let Ok(id) = TorrentIdOrHash::parse(hash) {
            let _ = self.rt().block_on(self.session().delete(id, false));
        }
    }
}

impl Drop for Swarm {
    fn drop(&mut self) {
        let (Some(rt), Some(session)) = (self.rt.take(), self.session.take()) else { return };
        rt.block_on(session.stop());
        // with it goes what it noted last, which its threads write down
        drop(session);
        rt.block_on(async { tokio::time::sleep(Duration::from_millis(300)).await });
        rt.shutdown_timeout(Duration::from_secs(1));
    }
}

fn unreadable() -> String {
    tr("This torrent can't be read").into()
}

// ---------------------------------------------------------------- one torrent

/// Takes in a .torrent file for the download `at` stands for. What's in it is known from then on.
pub fn keep(bytes: &[u8], now: &mut Now, at: &Path) -> Result<Details, End> {
    let d = details(bytes).ok_or_else(|| End::Failed(unreadable()))?;
    write(&at.with_extension("torrent"), bytes).map_err(|e| End::Failed(e.to_string()))?;
    (now.torrent, now.size) = (true, d.files.iter().filter(|f| f.real).map(|f| f.size).sum());
    Ok(d)
}

/// Does what's asked for, until it's done or `hold` says to stop. What it gives back: see `last_word`.
pub fn one(w: &Want, mut now: Now, at: &Path, hold: &Hold, limit: &Arc<Limit>, rules: &Rules, swarm: &Result<Swarm, String>) -> Option<Now> {
    let gone = crate::fetch::gone(&mut now);
    let (sharing, clean) = (now.state == State::Sharing, now.tag == CLEAN);
    (now.speed, now.connections, now.torrent) = (0, 0, true);
    if !sharing {
        now.state = State::Running;
    }
    now.error = gone;
    // until it's said again, what's noted about it counts for nothing
    now.tag.clear();
    let _ = write(at, now.lines());
    let end = match swarm {
        Ok(s) => all_of_it(w, &mut now, at, hold, limit, rules, s, sharing, clean),
        Err(e) => Err(End::Failed(e.clone())),
    };
    (now.speed, now.connections) = (0, 0);
    match end {
        Ok(()) => {}
        Err(End::Stopped) if now.state == State::Sharing => {}
        Err(End::Stopped | End::Torrent) => now.state = State::Paused,
        Err(End::Afresh(_)) => (now.state, now.error, now.tries, now.ended) = (State::Failed, unreadable(), w.tries, crate::history::now()),
        Err(End::Failed(why)) => (now.state, now.error, now.tries, now.ended) = (State::Failed, why, w.tries, crate::history::now()),
    }
    crate::fetch::last_word(at, now)
}

#[allow(clippy::too_many_arguments)]
fn all_of_it(w: &Want, now: &mut Now, at: &Path, hold: &Hold, limit: &Arc<Limit>, rules: &Rules, swarm: &Swarm, sharing: bool, clean: bool) -> Result<(), End> {
    let failed = |e: Error| End::Failed(e.to_string());
    if sharing && *hold.share.lock().unwrap_or_else(PoisonError::into_inner) == Share::Off {
        return done(now, at);
    }
    let bytes = match std::fs::read(at.with_extension("torrent")) {
        Ok(b) => b,
        // the one it was shared from is gone
        Err(_) if sharing => return done(now, at),
        Err(_) => swarm.look(&magnet(&w.url).ok_or_else(|| End::Failed(unreadable()))?, hold)?,
    };
    let d = keep(&bytes, now, at)?;
    if w.go == Go::Look {
        now.state = State::Queued;
        return Ok(());
    }
    let pick = picked(&w.pick, d.files.len());
    let wanted = || d.files.iter().zip(&pick).filter(|(f, p)| f.real && **p).map(|(f, _)| f);
    (now.size, now.folder) = (wanted().map(|f| f.size).sum(), !d.one);

    let fresh = !sharing && now.part.as_os_str().is_empty();
    if fresh {
        // a browser gives the name of the .torrent file
        let name = clean_name(if w.name.trim().is_empty() || crate::util::ext_of(&w.name, false) == "torrent" { &d.name } else { &w.name });
        let kind = wanted().max_by_key(|f| f.size).map(|f| crate::util::ext_of(&f.path.to_string_lossy(), false)).unwrap_or_default();
        let folder = if !w.folder.as_os_str().is_empty() { w.folder.clone() } else if rules.by_type { rules.folder.join(folder_for(&kind)) } else { rules.folder.clone() };
        (now.file, now.part) = std::fs::create_dir_all(&folder).and_then(|()| claim(&folder, &name, d.one)).map_err(failed)?;
        let _ = write(at, now.lines());
    } else if sharing && !now.file.exists() {
        return done(now, at);
    }

    let new = Arc::new(Disk {
        one: d.one,
        picked: pick.clone(),
        spare: at.with_extension("rest"),
        place: RwLock::new(Place::new(if sharing { now.file.clone() } else { now.part.clone() }, d.files.len())),
        open: AtomicUsize::new(0),
        whole: AtomicBool::new(sharing),
        limit: limit.clone(),
        files: d.files.clone(),
    });
    let (disk, been) = {
        let mut inside = swarm.inside.lock().unwrap_or_else(PoisonError::into_inner);
        match inside.get(&d.hash) {
            Some((id, _)) if *id != w.id => return Err(End::Failed(tr("This torrent is in the list already").into())),
            Some((_, disk)) => (disk.clone(), true),
            None => {
                inside.insert(d.hash.clone(), (w.id.clone(), new.clone()));
                (new, false)
            }
        }
    };
    if !been && !clean {
        // the process was killed: which pieces are there is found out by looking at each
        let _ = std::fs::remove_file(swarm.dir.join(format!("{}.bitv", d.hash)));
    }
    // what was fetched so far is gone: see `gone`
    let r = if now.error.is_empty() { exchange(w, now, at, hold, swarm, sharing, bytes, &d, &pick, &disk, fresh) } else { Err(End::Failed(std::mem::take(&mut now.error))) };
    if !matches!(r, Err(End::Stopped)) {
        swarm.forget(&d.hash);
    }
    r
}

#[allow(clippy::too_many_arguments)]
fn exchange(w: &Want, now: &mut Now, at: &Path, hold: &Hold, swarm: &Swarm, sharing: bool, bytes: Vec<u8>, d: &Details, pick: &[bool], disk: &Arc<Disk>, fresh: bool) -> Result<(), End> {
    let only = pick.contains(&false).then(|| (0..pick.len()).filter(|i| pick[*i]).collect());
    let o = AddTorrentOptions { paused: sharing, only_files: only, overwrite: true, output_folder: Some(String::new()), initial_peers: Some(swarm.peers.clone()), storage_factory: Some(Store(disk.clone()).boxed()), ..Default::default() };
    let t: Arc<ManagedTorrent> = match swarm.add(AddTorrent::from_bytes(bytes), o, hold)? {
        Some(Ok(AddTorrentResponse::Added(_, t))) => t,
        Some(Ok(AddTorrentResponse::AlreadyManaged(_, t))) => {
            let _ = swarm.rt().block_on(swarm.session().unpause(&t));
            t
        }
        Some(Err(e)) => return Err(End::Failed(e.root_cause().to_string())),
        _ => return Err(End::Failed(unreadable())),
    };
    let (before, had) = (now.up, now.got);
    let mut told = Instant::now() - Duration::from_secs(9);
    let mut path: std::collections::VecDeque<(Instant, u64)> = Default::default();
    let mut waits = sharing;
    loop {
        let s = t.stats();
        if let Some(why) = t.with_state(|s| if let ManagedTorrentState::Error(e) = s { Some(e.root_cause().to_string()) } else { None }) {
            return Err(End::Failed(why));
        }
        let checks = matches!(s.state, TorrentStatsState::Initializing { .. });
        if hold.stop.load(Relaxed) {
            let _ = swarm.rt().block_on(swarm.session().pause(&t));
            if !checks && disk.sync().is_ok() {
                now.tag = CLEAN.into();
            }
            now.up = before + s.uploaded_bytes;
            // not how far the look at what's there had come, which can be all of it
            now.got = if checks { had } else { there(false, fresh, s.progress_bytes, s.total_bytes, now.size) };
            return Err(End::Stopped);
        }
        if waits && !checks {
            // it was finished once: what changed since isn't given to anybody, nor fetched again
            if !s.finished {
                return done(now, at);
            }
            waits = false;
            let _ = swarm.rt().block_on(swarm.session().unpause(&t));
        }
        now.up = before + s.uploaded_bytes;
        now.connections = s.live.as_ref().map_or(0, |l| l.snapshot.peer_stats.live);
        if now.state == State::Sharing {
            let enough = match *hold.share.lock().unwrap_or_else(PoisonError::into_inner) {
                Share::Off => true,
                Share::Even => now.up >= now.size,
                Share::Always => false,
            };
            if enough && !waits {
                return done(now, at);
            }
        } else {
            now.state = if checks && !fresh { State::Checking } else { State::Running };
            now.got = there(checks, fresh, s.progress_bytes, s.total_bytes, now.size);
            if s.finished && !checks {
                finish(w, now, d, pick, disk).map_err(|e| End::Failed(e.to_string()))?;
                let _ = write(at, now.lines());
                hold.sharing.store(true, Relaxed);
                continue;
            }
        }
        let every = if now.state == State::Sharing { 3000 } else { 500 };
        if told.elapsed() >= Duration::from_millis(every) {
            told = Instant::now();
            path.push_back((told, s.live.as_ref().map_or(0, |l| l.snapshot.fetched_bytes)));
            while path.len() > 2 && path[1].0.elapsed() > Duration::from_secs(3) {
                path.pop_front();
            }
            let (then, had) = path[0];
            now.speed = if now.state == State::Running { ((path[path.len() - 1].1.saturating_sub(had)) as f64 / then.elapsed().as_secs_f64().max(0.5)) as u64 } else { 0 };
            let _ = write(at, now.lines());
        }
        std::thread::sleep(Duration::from_millis(if cfg!(test) { 20 } else { 200 }));
    }
}

/// How much of what's wanted is there. While the library looks at the files first, it says how much it has looked at: of a
/// new torrent there's nothing yet, whatever it says.
fn there(checks: bool, fresh: bool, progress: u64, total: u64, size: u64) -> u64 {
    if checks && fresh {
        return 0;
    }
    // counted in whole pieces, of which the first and last can be another file's in part
    (u128::from(progress) * u128::from(size) / u128::from(total.max(1))) as u64
}

/// Everything is there: marks where it's from, and gives it its name. It's shared from then on.
fn finish(w: &Want, now: &mut Now, d: &Details, pick: &[bool], disk: &Disk) -> std::io::Result<()> {
    disk.sync()?;
    // only which torrent it was, never where it was asked for
    let from = Want { url: bare(&d.hash, ""), private: w.private, ..Default::default() };
    let root = now.part.clone();
    (0..d.files.len()).filter(|i| d.files[*i].real && pick[*i]).for_each(|i| mark(&disk.path(&root, i), &from));
    now.file = disk.name(&now.file)?;
    (now.state, now.part, now.got, now.ended, now.tag) = (State::Sharing, PathBuf::new(), now.size, crate::history::now(), CLEAN.into());
    if !w.private {
        crate::history::note(crate::history::Deed::Download, std::slice::from_ref(&now.file), &[], &d.name);
    }
    Ok(())
}

/// Nothing more is to be done, so what was only for the exchange goes.
fn done(now: &mut Now, at: &Path) -> Result<(), End> {
    now.state = State::Done;
    now.tag.clear();
    let _ = std::fs::remove_dir_all(at.with_extension("rest"));
    let _ = std::fs::remove_file(at.with_extension("torrent"));
    Ok(())
}

/// Takes one out: what was fetched of it unless it's finished, and what's noted about it. No thread is at it any more.
pub fn remove(w: &Want, now: &Now, at: &Path, dir: &Path, swarm: Option<&Swarm>) {
    let file = at.with_extension("torrent");
    let hash = magnet(&w.url).map(|m| m.hash).or_else(|| std::fs::read(&file).ok().and_then(|b| details(&b)).map(|d| d.hash));
    if let Some(h) = hash {
        // another in the list can be the same torrent, and have it now
        let mine = |s: &Swarm| s.inside.lock().unwrap_or_else(PoisonError::into_inner).get(&h).is_none_or(|(id, _)| *id == w.id);
        if swarm.is_none_or(mine) {
            if let Some(s) = swarm {
                s.forget(&h);
            }
            for e in ["bitv", "torrent"] {
                let _ = std::fs::remove_file(dir.join(format!("{h}.{e}")));
            }
        }
    }
    // made by `claim`, and nothing else is ever deleted with all that's in it
    if now.part.extension().is_some_and(|e| e == "part") {
        let _ = if now.part.is_dir() { std::fs::remove_dir_all(&now.part) } else { std::fs::remove_file(&now.part) };
    }
    let _ = std::fs::remove_dir_all(at.with_extension("rest"));
    let _ = std::fs::remove_file(file);
}

/// What belongs to downloads that aren't in the list any more, as after a crash at the wrong moment.
pub fn tidy(list: &Path, ids: &HashSet<&str>) {
    for e in std::fs::read_dir(list).into_iter().flatten().flatten() {
        let p = e.path();
        let ours = p.extension().is_some_and(|x| x == "torrent" || x == "rest") && p.file_stem().is_some_and(|s| !ids.contains(s.to_string_lossy().as_ref()));
        // one being added has its .torrent first
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|t| t > Duration::from_secs(600));
        if ours && old {
            let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use librqbit::{create_torrent, spawn_utils::BlockingSpawner, CreateTorrentOptions};

    fn text(s: &str) -> String {
        format!("{}:{s}", s.len())
    }

    /// A .torrent file written by hand: path, size and attributes of each file.
    fn by_hand(files: &[(&[&str], u64, &str)], piece: u64) -> Vec<u8> {
        let list: String = files.iter().map(|(p, n, a)| format!("d4:attr{}6:lengthi{n}e4:pathl{}ee", text(a), p.iter().map(|s| text(s)).collect::<String>())).collect();
        let total: u64 = files.iter().fold(0, |a, f| a.saturating_add(f.1));
        let pieces = "x".repeat((total.div_ceil(piece.max(1)).min(1000) * 20) as usize);
        format!("d4:infod5:filesl{list}e4:name{}12:piece lengthi{piece}e6:pieces{}ee", text("Album"), text(&pieces)).into_bytes()
    }

    fn bytes(n: usize) -> Vec<u8> {
        (0..n as u64).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect()
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("daleris-torrent-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn alone(dir: &Path, peers: &[SocketAddr]) -> Swarm {
        Swarm::with(dir.to_path_buf(), false, Around { alone: true, dht: None, peers: peers.to_vec() }).unwrap()
    }

    impl Swarm {
        fn address(&self) -> SocketAddr {
            ([127, 0, 0, 1], self.session().listen_addr().unwrap().port()).into()
        }

        fn given(&self) -> u64 {
            self.session().with_torrents(|t| t.map(|(_, t)| t.stats().uploaded_bytes).sum())
        }
    }

    /// Somebody who has `what`, a file or a folder, and its .torrent.
    fn somebody(dir: &Path, what: &Path, private: bool) -> (Swarm, Vec<u8>) {
        let s = alone(&dir.join("somebody"), &[]);
        let made = s.rt().block_on(async { create_torrent(what, CreateTorrentOptions { piece_length: Some(64 << 10), ..Default::default() }, &BlockingSpawner::new(1)).await }).unwrap();
        let mut file = made.as_bytes().unwrap().to_vec();
        if what.is_dir() {
            // one with nothing in it, which the library can't make a torrent with
            let at = file.windows(8).position(|w| w == b"5:filesl").unwrap() + 8;
            file.splice(at..at, *b"d6:lengthi0e4:pathl7:3.emptyee");
        }
        if private {
            // the last in what's hashed, and that's the last there is
            file.splice(file.len() - 2..file.len() - 2, *b"7:privatei1e");
        }
        let o = AddTorrentOptions { overwrite: true, output_folder: Some(made.output_folder.to_str().unwrap().into()), ..Default::default() };
        let t = s.rt().block_on(s.session().add_torrent(AddTorrent::from_bytes(file.clone()), Some(o))).unwrap().into_handle().unwrap();
        s.rt().block_on(t.wait_until_initialized()).unwrap();
        assert!(t.stats().finished);
        (s, file)
    }

    struct Try {
        dir: PathBuf,
        at: PathBuf,
        want: Want,
        hold: Arc<Hold>,
        limit: Arc<Limit>,
        rules: Rules,
    }

    fn new(dir: &Path, file: &[u8]) -> Try {
        let at = dir.join("list").join("1.now");
        write(&at.with_extension("torrent"), file).unwrap();
        let d = details(file).unwrap();
        let rules = Rules { folder: dir.join("to"), by_type: false, at_once: 3, connections: 6, limit: 0, check: false, torrents: Some(Default::default()) };
        Try { at, want: Want { id: "1".into(), url: bare(&d.hash, "x"), ..Default::default() }, hold: Default::default(), limit: Default::default(), rules, dir: dir.into() }
    }

    impl Try {
        fn now(&self) -> Now {
            std::fs::read_to_string(&self.at).ok().and_then(|s| Now::read(&s)).unwrap_or_default()
        }

        fn run(&self, s: Swarm) -> (Now, Swarm) {
            let s = Ok(s);
            one(&self.want, self.now(), &self.at, &self.hold, &self.limit, &self.rules, &s);
            (self.now(), s.unwrap_or_else(|_: String| unreachable!()))
        }

        /// Runs until this much is there, and what's there then.
        fn run_until(&self, s: Swarm, enough: impl Fn(&Now) -> bool + Sync) -> (Now, Swarm) {
            std::thread::scope(|t| {
                t.spawn(|| {
                    let end = Instant::now() + Duration::from_secs(30);
                    while !enough(&self.now()) && Instant::now() < end {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    self.hold.stop.store(true, Relaxed);
                });
                self.run(s)
            })
        }
    }

    fn below(dir: &Path) -> Vec<String> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if e.path().is_dir() {
                out.extend(below(&e.path()).iter().map(|n| format!("{name}/{n}")));
            } else {
                out.push(name);
            }
        }
        out.sort();
        out
    }

    /// A folder with a large file, a small one, and one in a folder of its own.
    fn album(dir: &Path) -> PathBuf {
        let a = dir.join("has").join("Album");
        std::fs::create_dir_all(a.join("more")).unwrap();
        for (n, d) in [("1.bin", bytes(3_000_001)), ("2.txt", b"hello".to_vec()), ("more/4.bin", bytes(700_000))] {
            std::fs::write(a.join(n), d).unwrap();
        }
        a
    }

    #[test]
    fn a_torrent_comes_from_somebody_who_has_it() {
        let dir = folder("whole");
        let has = album(&dir);
        let (them, file) = somebody(&dir, &has, false);
        let mut t = new(&dir, &file);
        // first what's in it, from a link alone
        std::fs::remove_file(t.at.with_extension("torrent")).unwrap();
        t.want.go = Go::Look;
        let (n, s) = t.run(alone(&dir.join("torrents"), &[them.address()]));
        assert_eq!((n.state, n.size, n.torrent, n.error.as_str()), (State::Queued, 3_700_006, true, ""));
        assert_eq!(details(&std::fs::read(t.at.with_extension("torrent")).unwrap()).unwrap().files.len(), 4);
        assert!(!dir.join("to").exists());

        t.want.go = Go::Run;
        // what a browser calls it, which is the .torrent file's name
        t.want.name = "ubuntu.iso.Torrent".into();
        std::fs::create_dir_all(dir.join("to/Album")).unwrap();
        let (n, _s) = t.run(s);
        assert_eq!((n.state, n.error.as_str(), n.got, n.size), (State::Done, "", 3_700_006, 3_700_006));
        assert_eq!(n.file, dir.join("to").join("Album (2)"));
        assert_eq!(below(&n.file), ["1.bin", "2.txt", "3.empty", "more/4.bin"]);
        for f in below(&n.file) {
            assert!(std::fs::read(n.file.join(&f)).unwrap() == std::fs::read(has.join(&f)).unwrap(), "{f} is another one");
        }
        assert_eq!((below(&dir.join("to")).len(), below(&dir.join("list"))), (4, vec!["1.now".to_string()]), "nothing else is left");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_new_one_is_not_all_there_while_it_is_looked_at() {
        assert_eq!(there(true, true, 1000, 1000, 1000), 0);
        assert_eq!(there(true, false, 500, 1000, 1000), 500, "how far the look at one from before has come");
        assert_eq!(there(false, true, 250, 1000, 800), 200);
        assert_eq!(there(false, true, 0, 0, 0), 0);
    }

    #[test]
    fn a_pause_keeps_what_is_there_also_when_the_process_ends() {
        let dir = folder("pause");
        let has = dir.join("film.bin");
        let data = bytes(12 << 20);
        std::fs::write(&has, &data).unwrap();
        let (them, file) = somebody(&dir, &has, false);
        them.limit(0, 3 << 20);
        let mut t = new(&dir, &file);
        let mut s = alone(&dir.join("torrents"), &[them.address()]);
        for (part, ends) in [(3 << 20, false), (6 << 20, true)] {
            t.hold = Default::default();
            let n;
            (n, s) = t.run_until(s, |n| n.got > part);
            assert_eq!((n.state, n.tag.as_str()), (State::Paused, CLEAN));
            assert!(n.got > part && n.got < n.size && n.part.exists() && !n.file.exists(), "{n:?}");
            if ends {
                drop(s);
                s = alone(&dir.join("torrents"), &[them.address()]);
            }
        }
        // its drive isn't there for a while: nothing is begun again in its place
        let (to, away) = (dir.join("to"), dir.join("away"));
        std::fs::rename(&to, &away).unwrap();
        std::fs::create_dir(&to).unwrap();
        t.hold = Default::default();
        let (n, s) = t.run(s);
        assert!(n.state == State::Failed && !n.error.is_empty() && n.got > 6 << 20, "{n:?}");
        assert_eq!(std::fs::read_dir(&to).unwrap().count(), 0);
        std::fs::remove_dir(&to).unwrap();
        std::fs::rename(&away, &to).unwrap();
        them.limit(0, 0);
        t.hold = Default::default();
        let (n, _s) = t.run(s);
        assert_eq!((n.state, n.error.as_str()), (State::Done, ""));
        assert!(std::fs::read(&n.file).unwrap() == data, "the file is another one");
        // what was on its way at each pause comes again
        assert!(them.given() < 18 << 20, "it began from the start: {}", them.given());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn it_goes_on_after_the_process_was_killed() {
        let dir = folder("killed");
        let has = dir.join("film.bin");
        let data = bytes(12 << 20);
        std::fs::write(&has, &data).unwrap();
        let (them, file) = somebody(&dir, &has, false);
        them.limit(0, 4 << 20);
        let t = new(&dir, &file);
        let (list, copy) = (dir.join("list"), dir.join("copy"));
        let copied = |n: &Now| {
            if n.got < 5 << 20 {
                return false;
            }
            // as the disk is when it's killed right now
            for (from, to) in [(&list, "list"), (&dir.join("torrents"), "torrents"), (&dir.join("to"), "to")] {
                std::fs::create_dir_all(copy.join(to)).unwrap();
                std::fs::read_dir(from).unwrap().flatten().for_each(|f| drop(std::fs::copy(f.path(), copy.join(to).join(f.file_name()))));
            }
            true
        };
        let (_, s) = t.run_until(s_of(&dir, &them), copied);
        drop(s);
        for d in ["list", "torrents", "to"] {
            std::fs::remove_dir_all(dir.join(d)).unwrap();
            std::fs::rename(copy.join(d), dir.join(d)).unwrap();
        }
        let n = t.now();
        assert_eq!((n.state, n.tag.as_str()), (State::Running, ""));
        // the disk may not have got all of it
        write_at(&std::fs::OpenOptions::new().write(true).open(&n.part).unwrap(), 200_000, &[0; 1000]).unwrap();
        them.limit(0, 0);
        let before = them.given();
        let t = Try { hold: Default::default(), ..t };
        let (n, _s) = t.run(s_of(&dir, &them));
        assert_eq!((n.state, n.error.as_str()), (State::Done, ""));
        assert!(std::fs::read(&n.file).unwrap() == data, "the file is another one");
        assert!(them.given() - before < 9 << 20, "it began from the start");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn s_of(dir: &Path, them: &Swarm) -> Swarm {
        alone(&dir.join("torrents"), &[them.address()])
    }

    #[test]
    fn only_the_files_chosen_come() {
        let dir = folder("pick");
        let has = album(&dir);
        let (them, file) = somebody(&dir, &has, false);
        let mut t = new(&dir, &file);
        let d = details(&file).unwrap();
        let on: Vec<bool> = d.files.iter().map(|f| f.path.ends_with("2.txt") || f.path.ends_with("4.bin")).collect();
        t.want.pick = pick_text(&on);
        t.want.name = "Some of it".into();
        let (n, _s) = t.run(s_of(&dir, &them));
        assert_eq!((n.state, n.error.as_str(), n.got, n.size), (State::Done, "", 700_005, 700_005));
        assert_eq!(below(&dir.join("to")), ["Some of it/2.txt", "Some of it/more/4.bin"]);
        assert!(std::fs::read(n.file.join("more/4.bin")).unwrap() == bytes(700_000));
        assert_eq!(below(&dir.join("list")), ["1.now"]);
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!((pick_text(&[true, false, true, true]), pick_text(&[true; 3])), ("0,2-3".into(), String::new()));
        assert_eq!(picked("0,2-3", 4), [true, false, true, true]);
        for odd in ["", "9", "x-1", "3-1"] {
            assert_eq!(picked(odd, 2), [true, true], "{odd}");
        }
        assert_eq!(picked("1-18446744073709551615", 3), [false, true, true]);
    }

    #[test]
    fn it_is_shared_until_as_much_was_given() {
        let dir = folder("share");
        let has = dir.join("film.bin");
        let data = bytes(2 << 20);
        std::fs::write(&has, &data).unwrap();
        let (them, file) = somebody(&dir, &has, false);
        let t = new(&dir, &file);
        *t.hold.share.lock().unwrap() = Share::Even;
        let (n, s) = t.run_until(s_of(&dir, &them), |n| n.state == State::Sharing);
        assert_eq!((n.state, n.tag.as_str(), n.up), (State::Sharing, CLEAN, 0));
        assert!(n.file.exists() && n.got == n.size);
        // it goes on with that after a restart, without the one it had it from
        drop(s);
        drop(them);
        let t = Try { hold: Default::default(), ..t };
        *t.hold.share.lock().unwrap() = Share::Even;
        let s = alone(&dir.join("torrents"), &[]);
        let us = s.address();
        let other = dir.join("other");
        let o = new(&other, &file);
        let (n, got) = std::thread::scope(|sc| {
            let ours = sc.spawn(|| t.run(s).0);
            let theirs = o.run(alone(&other.join("torrents"), &[us])).0;
            (ours.join().unwrap(), theirs)
        });
        assert_eq!((got.state, got.error.as_str()), (State::Done, ""));
        assert!(std::fs::read(&got.file).unwrap() == data);
        assert_eq!(n.state, State::Done);
        assert!(n.up >= n.size, "{} given", n.up);

        // a file that was changed since is neither given on nor made right again
        write(&t.at.with_extension("torrent"), &file).unwrap();
        std::fs::write(&n.file, b"mine now").unwrap();
        write(&t.at, Now { state: State::Sharing, ..n.clone() }.lines()).unwrap();
        *t.hold.share.lock().unwrap() = Share::Always;
        assert_eq!(t.run(alone(&dir.join("torrents"), &[us])).0.state, State::Done);
        assert_eq!(std::fs::read(&n.file).unwrap(), b"mine now");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn torrents_and_the_web_share_one_limit() {
        let dir = folder("limit");
        let has = dir.join("film.bin");
        std::fs::write(&has, bytes(4 << 20)).unwrap();
        let (them, file) = somebody(&dir, &has, false);
        let t = new(&dir, &file);
        const RATE: u64 = 2 << 20;
        t.limit.set(RATE);
        let s = s_of(&dir, &them);
        // as `serve` does it with one of each
        s.limit(RATE / 2, 0);
        let (web, start) = (std::sync::atomic::AtomicUsize::new(0), Instant::now());
        let done = Hold::default();
        std::thread::scope(|sc| {
            sc.spawn(|| {
                while !done.stop.load(Relaxed) {
                    t.limit.take(16 << 10, &done);
                    web.fetch_add(16 << 10, Relaxed);
                }
            });
            assert_eq!(t.run(s).0.state, State::Done);
            done.stop.store(true, Relaxed);
        });
        let (secs, web) = (start.elapsed().as_secs_f64(), web.load(Relaxed) as f64);
        let all = (4 << 20) as f64 + web;
        assert!(web > (1 << 20) as f64, "the web got only {web}");
        assert!(all < RATE as f64 * (secs + 1.0), "{all} in {secs} s");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Somebody in the network where everybody asks everybody, who only listens for a torrent's hash.
    fn listener(hash: Vec<u8>) -> (SocketAddr, Arc<AtomicBool>) {
        let u = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let heard = Arc::new(AtomicBool::new(false));
        let (at, h) = (u.local_addr().unwrap(), heard.clone());
        std::thread::spawn(move || {
            let mut buf = [0u8; 2000];
            while let Ok((n, from)) = u.recv_from(&mut buf) {
                let q = &buf[..n];
                if q.windows(20).any(|w| w == hash) {
                    h.store(true, Relaxed);
                }
                // "1:t2:xy" is what the answer has to bring back
                let Some(t) = q.windows(3).rposition(|w| w == b"1:t") else { continue };
                let len = usize::from(q[t + 3] - b'0');
                // it's the only one it knows
                let mut a = b"d1:rd2:id20:abcdefghijklmnopqrst5:nodes26:abcdefghijklmnopqrst\x7f\0\0\x01".to_vec();
                a.extend_from_slice(&at.port().to_be_bytes());
                a.extend_from_slice(b"e1:t");
                a.extend_from_slice(&q[t + 3..t + 5 + len]);
                a.extend_from_slice(b"1:y1:re");
                let _ = u.send_to(&a, from);
            }
        });
        (at, heard)
    }

    #[test]
    fn a_private_torrent_is_told_to_nobody() {
        for private in [false, true] {
            let dir = folder(if private { "private" } else { "public" });
            let has = dir.join("film.bin");
            std::fs::write(&has, bytes(6 << 20)).unwrap();
            let (them, file) = somebody(&dir, &has, private);
            them.limit(0, 1 << 20);
            let d = details(&file).unwrap();
            assert_eq!(d.private, private);
            let (at, heard) = listener(percent(&d.hash.as_bytes().chunks(2).map(|h| format!("%{}", std::str::from_utf8(h).unwrap())).collect::<String>()));
            let s = Swarm::with(dir.join("torrents"), false, Around { alone: true, dht: Some(vec![at.to_string()]), peers: vec![them.address()] }).unwrap();
            let t = new(&dir, &file);
            let (n, _s) = t.run_until(s, |n| n.got > 4 << 20 || heard.load(Relaxed));
            assert_eq!(heard.load(Relaxed), !private, "{n:?}");
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn names_in_a_torrent_lead_nowhere() {
        let d = details(&by_hand(
            &[
                (&["con.txt"], 10, ""),
                (&["C:"], 10, ""),
                (&["C:evil.exe"], 10, ""),
                (&["pic\u{202e}gpj.exe"], 10, ""),
                (&["a"], 10, ""),
                (&["a."], 10, ""),
                (&["A "], 10, ""),
                (&["a (2)"], 10, ""),
                (&["a", "b"], 10, ""),
                (&["a.", "b"], 10, ""),
                (&["...", " ", "x\ny:z"], 10, ""),
                (&[".pad", "6"], 6, "p"),
                (&["link"], 0, "l"),
            ],
            64,
        ))
        .unwrap();
        assert_eq!((d.name.as_str(), d.one, d.private), ("Album", false, false));
        let names: Vec<String> = d.files.iter().filter(|f| f.real).map(|f| f.path.to_string_lossy().replace('\\', "/")).collect();
        assert_eq!(names, ["_con.txt", "C_", "C_evil.exe", "picgpj.exe", "a", "a (2)", "A (3)", "a (2) (2)", "a (4)/b", "a (5)/b", "download/download/x_y_z"]);
        assert!(d.files.iter().all(|f| f.path.components().all(|c| matches!(c, std::path::Component::Normal(_)))));
        assert_eq!(d.files.iter().filter(|f| !f.real).count(), 2);
        let lower: HashSet<String> = names.iter().map(|n| n.to_lowercase()).collect();
        assert_eq!(lower.len(), names.len());

        for (bad, why) in [
            (by_hand(&[(&["..", "x"], 10, "")], 64), "a way up"),
            (by_hand(&[(&["/etc/passwd"], 10, "")], 64), "a path as a name"),
            (by_hand(&[(&["..\\x"], 10, "")], 64), "the same for Windows"),
            (by_hand(&[(&["x"], 10, "")], 0), "pieces of nothing"),
            (by_hand(&[(&["x"], 0, "")], 64), "nothing in it"),
            (by_hand(&[(&["x"], u64::MAX, ""), (&["y"], u64::MAX, "")], 64), "more than there is"),
            (by_hand(&[(&["x"], 1 << 40, "")], 64), "fewer pieces than it says"),
            (by_hand(&[(&["l"], 10, "l")], 64), "only a link"),
            (by_hand(&[(&["x"; 100], 10, "")], 64), "too deep"),
            (b"l".repeat(1 << 20), "a list in a list in a list"),
            (Vec::new(), "no file"),
            (vec![b'x'; MOST_DETAILS + 1], "too large"),
        ] {
            assert_eq!(details(&bad), None, "{why}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn files_with_bad_names_are_written_under_good_ones() {
        let dir = folder("names");
        let has = dir.join("has").join("nul");
        std::fs::create_dir_all(has.join("aux.")).unwrap();
        for f in ["a:b", "x ", "x", "aux./y"] {
            std::fs::write(has.join(f), f).unwrap();
        }
        let (them, file) = somebody(&dir, &has, false);
        let (n, _s) = new(&dir, &file).run(s_of(&dir, &them));
        assert_eq!((n.state, n.error.as_str()), (State::Done, ""));
        assert_eq!(n.file, dir.join("to").join("_nul"));
        assert_eq!(below(&n.file), ["3.empty", "_aux/y", "a_b", "x", "x (2)"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_the_known_parts_of_a_magnet_link_count() {
        let h = "a621779b5e3d486e127c3efbca9b6f8d135f52e5";
        let m = magnet(&format!("magnet:?dn=A+b%2F..&xt=urn:btih:{}&so=0-18446744073709551615&tr=udp%3A%2F%2Fa.example%3A1&tr.1=https://b.example/key?x%3D1&tr=file:///etc/passwd&tr=-o&x.pe=10.0.0.1:1", h.to_uppercase())).unwrap();
        assert_eq!((m.hash.as_str(), m.name.as_str()), (h, "A b/.."));
        assert_eq!(m.link(), format!("magnet:?xt=urn:btih:{h}&tr=udp%3A%2F%2Fa.example%3A1&tr=https%3A%2F%2Fb.example%2Fkey%3Fx%3D1"));
        assert_eq!(bare(&m.hash, "a b"), format!("magnet:?xt=urn:btih:{h}&dn=a%20b"));
        // the 32 letters some write
        assert_eq!(magnet("MAGNET:?xt=urn:btih:UYQXPG26HVEG4ET4H354VG3PRUJV6UXF").unwrap().hash, h);
        for bad in ["magnet:", "magnet:?dn=x", "magnet:?xt=urn:btih:12", &format!("magnet:?xt=urn:btih:{h}\n"), &format!("https://a/?xt=urn:btih:{h}"), "magnet:?xt=urn:btih:ä0000000000000000000000000000000", "", "mägnet:?"] {
            assert_eq!(magnet(bad), None, "{bad}");
        }
        assert!(leads_to_one("https://a.example/x.TORRENT?key=1") && !leads_to_one("https://a.example/x.zip?x.torrent") && !leads_to_one("file:///x.torrent"));
    }

    #[test]
    fn the_same_torrent_twice_is_refused_and_removing_takes_only_its_own() {
        let dir = folder("twice");
        let has = dir.join("film.bin");
        std::fs::write(&has, bytes(6 << 20)).unwrap();
        let (them, file) = somebody(&dir, &has, false);
        them.limit(0, 1 << 20);
        let t = new(&dir, &file);
        let (n, s) = t.run_until(s_of(&dir, &them), |n| n.got > 0);
        assert_eq!(n.state, State::Paused);
        let other = Try { at: t.at.with_file_name("2.now"), want: Want { id: "2".into(), ..t.want.clone() }, hold: Default::default(), limit: Default::default(), rules: t.rules.clone(), dir: dir.clone() };
        write(&other.at.with_extension("torrent"), &file).unwrap();
        let (o, s) = other.run(s);
        assert_eq!(o.state, State::Failed);
        remove(&other.want, &o, &other.at, &dir.join("torrents"), Some(&s));
        assert!(!o.part.exists() && n.part.exists() && t.at.with_extension("torrent").exists());
        // somebody's own folder is never one that's deleted
        let mine = dir.join("mine");
        std::fs::create_dir_all(&mine).unwrap();
        remove(&t.want, &Now { part: mine.clone(), ..n.clone() }, &t.at, &dir.join("torrents"), Some(&s));
        assert!(mine.exists());
        write(&t.at.with_extension("torrent"), &file).unwrap();
        remove(&t.want, &n, &t.at, &dir.join("torrents"), Some(&s));
        assert!(!n.part.exists() && !t.at.with_extension("torrent").exists());
        drop(s);
        assert!(other.dir.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
