//! Packing a tar, plain or compressed, and a 7z, on every processor core. What to pack, the ZIP and what goes for all of
//! them is in `archives`.

use super::archives::{IN_MEMORY, ToPack};
use super::*;
use crate::archive::Packed;
use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, Write};
use std::sync::mpsc::{SyncSender, sync_channel};

/// LZMA for each strength: its level, how many at once at the most, as each takes about 100 MB from the second on and
/// 200 MB for the last, and how much each gets to pack.
const LZMA: [(u32, usize, usize); 3] = [(1, 16, 4 << 20), (6, 12, 16 << 20), (7, 6, 32 << 20)];

fn cores() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16)
}

/// Not `ErrorKind::Interrupted`, which means "try again" to whoever copies.
fn stopped() -> io::Error {
    io::ErrorKind::Other.into()
}

/// What has been read and isn't packed yet, by the item it belongs to. How far the job is goes by what's packed: many
/// blocks are read long before.
type Unpacked = Mutex<VecDeque<(usize, u64)>>;

/// Cuts what's written into blocks, which the cores pack at the same time, each to an end of its own. They're written one
/// after the other, which every one of the formats allows, as pigz, pbzip2 and pzstd do it too.
struct Cutter {
    block: Vec<u8>,
    size: usize,
    work: Sender<(Vec<u8>, SyncSender<io::Result<Vec<u8>>>)>,
    order: SyncSender<Receiver<io::Result<Vec<u8>>>>,
}

impl Cutter {
    fn cut(&mut self) -> io::Result<()> {
        if self.block.is_empty() {
            return Ok(());
        }
        let (tx, rx) = sync_channel(1);
        // waits here while enough are on their way
        self.order.send(rx).map_err(|_| stopped())?;
        self.work.send((std::mem::take(&mut self.block), tx)).map_err(|_| stopped())
    }
}

impl Write for Cutter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = buf.len().min(self.size - self.block.len());
        self.block.extend_from_slice(&buf[..n]);
        if self.block.len() == self.size {
            self.cut()?;
        }
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A file as a tar needs it: exactly as long as its header says, whatever happens to it meanwhile.
struct Exact<'a> {
    job: &'a Job,
    unpacked: &'a Unpacked,
    item: usize,
    first: io::Cursor<Vec<u8>>,
    file: File,
    left: u64,
    /// why it's filled up with zeros
    short: Option<String>,
}

impl Read for Exact<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if !self.job.goes_on() {
            return Err(stopped());
        }
        let most = buf.len().min(self.left.min(usize::MAX as u64) as usize);
        let buf = &mut buf[..most];
        if buf.is_empty() {
            return Ok(0);
        }
        let mut n = 0;
        if self.short.is_none() {
            n = self.first.read(buf)?;
            if n == 0 {
                match self.file.read(buf) {
                    Ok(0) => self.short = Some(tr("It got shorter while it was read, so it isn't whole in the archive").into()),
                    Ok(got) => n = got,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(e),
                    Err(_) => self.short = Some(tr("It couldn't be read to its end, so it isn't whole in the archive").into()),
                }
            }
        }
        if n == 0 {
            buf.fill(0);
            n = buf.len();
        }
        self.left -= n as u64;
        self.unpacked.lock().unwrap().push_back((self.item, n as u64));
        Ok(n)
    }
}

/// A file that's packed into a 7z.
struct Reading<'a, R> {
    job: &'a Job,
    item: usize,
    from: R,
    /// what's read counts as packed
    counts: bool,
    failed: Option<io::Error>,
}

impl<R: Read> Read for Reading<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if !self.job.goes_on() {
            return Err(stopped());
        }
        loop {
            match self.from.read(buf) {
                Ok(n) => {
                    if self.counts && n > 0 {
                        self.job.packed(self.item, n as u64);
                    }
                    return Ok(n);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => {
                    self.failed = Some(e);
                    return Err(stopped());
                }
            }
        }
    }
}

/// Reads until `buf` is full or there's no more.
fn fill(file: &mut File, buf: &mut Vec<u8>, most: u64) -> io::Result<()> {
    file.take(most).read_to_end(buf).map(|_| ())
}

fn seven_io(e: sevenz_rust2::Error) -> io::Error {
    match e {
        sevenz_rust2::Error::Io(e, _) | sevenz_rust2::Error::FileOpen(e, _) => e,
        e => io::Error::other(e.to_string()),
    }
}

/// An item as a 7z keeps it, with the permissions of Unix where 7-Zip has them too.
fn entry_of(f: &ToPack) -> sevenz_rust2::ArchiveEntry {
    let mut e = if f.md.is_dir() { sevenz_rust2::ArchiveEntry::new_directory(&f.name) } else { sevenz_rust2::ArchiveEntry::new_file(&f.name) };
    if let Ok(t) = f.md.modified() {
        (e.has_last_modified_date, e.last_modified_date) = (true, filetime(t).into());
    }
    e.has_windows_attributes = true;
    #[cfg(windows)]
    {
        // read-only, hidden, system, folder and archive
        e.windows_attributes = std::os::windows::fs::MetadataExt::file_attributes(&f.md) & 0x37;
    }
    #[cfg(unix)]
    {
        let mode = std::os::unix::fs::PermissionsExt::mode(&f.md.permissions());
        e.windows_attributes = if f.md.is_dir() { 0x10 } else { 0x20 } | 0x8000 | (mode & 0xffff) << 16;
    }
    e
}

impl Job {
    // ------------------------------------------------------------ tar

    pub(super) fn pack_tar(&self, out: File, list: &[ToPack], packed: Packed) -> io::Result<File> {
        let strength = self.packing.strength;
        let (at_once, size) = match packed {
            Packed::Not => (1, 1 << 20),
            Packed::Gz => (cores(), 1 << 20),
            // as many of its own blocks of 100 to 900 KB as fit
            Packed::Bz2 => (cores(), 3_600_000),
            Packed::Xz => (cores().min(LZMA[strength].1), LZMA[strength].2),
            Packed::Zst => (cores(), 16 << 20),
        };
        let unpacked = Unpacked::default();
        let (work, todo) = channel::<(Vec<u8>, SyncSender<io::Result<Vec<u8>>>)>();
        let (order, done) = sync_channel::<Receiver<io::Result<Vec<u8>>>>(at_once);
        let todo = Mutex::new(todo);
        std::thread::scope(|s| {
            for _ in 0..at_once {
                s.spawn(|| {
                    loop {
                        let next = todo.lock().unwrap().recv();
                        let Ok((block, back)) = next else { return };
                        let _ = back.send(self.squeeze(block, packed, &unpacked));
                    }
                });
            }
            let writer = s.spawn(move || -> io::Result<File> {
                let mut out = out;
                for block in done {
                    out.write_all(&block.recv().map_err(|_| stopped())??)?;
                }
                Ok(out)
            });
            let mut tar = tar::Builder::new(Cutter { block: Vec::new(), size, work, order });
            let filled = list.iter().try_for_each(|f| self.into_tar(&mut tar, f, &unpacked)).and_then(|()| tar.into_inner()).and_then(|mut last| last.cut());
            // what went wrong with the disk says more than that nobody took any more
            let written = writer.join().unwrap_or_else(|_| Err(stopped()));
            written.and_then(|out| filled.map(|()| out))
        })
    }

    /// Packs a block, and counts it.
    fn squeeze(&self, block: Vec<u8>, packed: Packed, unpacked: &Unpacked) -> io::Result<Vec<u8>> {
        let strength = self.packing.strength;
        let count = |mut n: u64| {
            let mut q = unpacked.lock().unwrap();
            while let Some((item, left)) = q.front_mut().filter(|_| n > 0) {
                let (item, now) = (*item, n.min(*left));
                (n, *left) = (n - now, *left - now);
                if *left == 0 {
                    q.pop_front();
                }
                self.packed(item, now);
            }
        };
        let feed = |to: &mut dyn Write| {
            // in small pieces, so a stop doesn't have to wait for a whole block
            block.chunks(64 << 10).try_for_each(|piece| {
                if !self.goes_on() {
                    return Err(stopped());
                }
                to.write_all(piece)?;
                count(piece.len() as u64);
                Ok(())
            })
        };
        let out = Vec::with_capacity(block.len() / 2);
        match packed {
            Packed::Not => {
                count(block.len() as u64);
                Ok(block)
            }
            Packed::Gz => {
                let mut w = flate2::write::GzEncoder::new(out, flate2::Compression::new([1, 6, 9][strength]));
                feed(&mut w)?;
                w.finish()
            }
            Packed::Bz2 => {
                let mut w = bzip2::write::BzEncoder::new(out, bzip2::Compression::new([1, 6, 9][strength]));
                feed(&mut w)?;
                w.finish()
            }
            Packed::Xz => {
                let mut o = lzma_rust2::XzOptions::with_preset(LZMA[strength].0);
                if strength == 2 {
                    o.lzma_options.nice_len = lzma_rust2::LzmaOptions::NICE_LEN_MAX;
                }
                let mut w = lzma_rust2::XzWriter::new(out, o)?;
                feed(&mut w)?;
                w.finish()
            }
            Packed::Zst => {
                let mut w = zstd::stream::write::Encoder::new(out, [1, 3, 19][strength])?;
                w.include_checksum(true)?;
                feed(&mut w)?;
                w.finish()
            }
        }
    }

    /// One item. An error is one of the archive; what's wrong with the item itself is noted.
    fn into_tar(&self, tar: &mut tar::Builder<Cutter>, f: &ToPack, unpacked: &Unpacked) -> io::Result<()> {
        if !self.goes_on() {
            return Err(stopped());
        }
        let mut h = tar::Header::new_gnu();
        // seconds since 1970, which older ones aren't
        h.set_mtime(f.md.modified().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            h.set_mode(f.md.mode() & 0o7777);
            h.set_uid(f.md.uid().into());
            h.set_gid(f.md.gid().into());
        }
        #[cfg(not(unix))]
        h.set_mode(if f.md.is_dir() { 0o755 } else { 0o644 });
        h.set_size(0);
        let name = f.raw.clone().unwrap_or_else(|| PathBuf::from(&f.name));
        if f.md.is_dir() {
            h.set_entry_type(tar::EntryType::Directory);
            return tar.append_data(&mut h, name.join(""), io::empty());
        }
        self.taking_up(f);
        if f.md.is_symlink() {
            h.set_entry_type(tar::EntryType::Symlink);
            let Some(to) = self.or_failed(f, std::fs::read_link(&f.path)) else { return Ok(()) };
            self.unpacked_link(f, unpacked);
            return tar.append_link(&mut h, name, to);
        }
        // the beginning before anything of it is in the archive: most of what can't be read says so here
        let mut first = Vec::new();
        let opened = File::open(&f.path).and_then(|mut file| fill(&mut file, &mut first, 256 << 10).and_then(|()| Ok((file.metadata()?.len(), file))));
        let Some((len, file)) = self.or_failed(f, opened) else { return Ok(()) };
        let size = if first.len() < 256 << 10 { first.len() as u64 } else { len.max(first.len() as u64) };
        h.set_size(size);
        let mut from = Exact { job: self, unpacked, item: f.item, first: io::Cursor::new(first), file, left: size, short: None };
        tar.append_data(&mut h, name, &mut from)?;
        if let Some(why) = from.short {
            self.fail(&f.path, &why);
        }
        Ok(())
    }

    /// The bytes of a link's name were counted as what there is to do.
    fn unpacked_link(&self, f: &ToPack, unpacked: &Unpacked) {
        unpacked.lock().unwrap().push_back((f.item, f.md.len()));
    }

    // ------------------------------------------------------------ 7z

    pub(super) fn pack_7z(&self, out: File, list: &[ToPack]) -> io::Result<File> {
        use sevenz_rust2::{ArchiveWriter, EncoderConfiguration, EncoderMethod, encoder_options::{AesEncoderOptions, Lzma2Options}};
        let (level, at_once, size) = LZMA[self.packing.strength];
        let at_once = at_once.min(cores());
        let lock = self.packing.password.as_deref().map(|w| EncoderConfiguration::from(AesEncoderOptions::new(w.into())));
        let methods = |o: Option<Lzma2Options>| -> Vec<EncoderConfiguration> {
            let how = match o {
                Some(mut o) => {
                    if self.packing.strength == 2 {
                        o.set_nice_len(273);
                    }
                    Some(o.into())
                }
                // locking alone is a way of its own
                None => lock.is_none().then(|| EncoderMethod::COPY.into()),
            };
            lock.iter().cloned().chain(how).collect()
        };
        let mut seven = ArchiveWriter::new(BufWriter::with_capacity(1 << 20, &out)).map_err(seven_io)?;
        // the list of names is locked like what's in the files
        seven.set_encrypt_header(true);
        seven.set_content_methods(methods(Some(Lzma2Options::from_level(level))));
        for f in list.iter().filter(|f| f.md.is_dir()) {
            seven.push_archive_entry(entry_of(f), None::<&[u8]>).map_err(seven_io)?;
        }

        // small files together, which packs them better, and several such blocks at the same time
        let is_small = |f: &&ToPack| !f.md.is_dir() && f.md.len() <= IN_MEMORY;
        let mut blocks: Vec<Vec<&ToPack>> = Vec::new();
        for stored in [false, true] {
            let mut room = 0;
            for f in list.iter().filter(is_small).filter(|f| f.is_packed() == stored) {
                // no file is ever counted as nothing, so there can't be a million in one
                let len = f.md.len().max(1024);
                if len > room {
                    blocks.push(Vec::new());
                    room = size as u64;
                }
                room = room.saturating_sub(len);
                blocks.last_mut().unwrap().push(f);
            }
        }
        let next = AtomicUsize::new(0);
        let (tx, rx) = sync_channel(2);
        std::thread::scope(|s| -> io::Result<()> {
            for _ in 0..at_once.min(blocks.len()) {
                let (tx, blocks, next, methods) = (tx.clone(), &blocks, &next, &methods);
                s.spawn(move || {
                    while let Some(block) = blocks.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let how = methods((!block[0].is_packed()).then(|| Lzma2Options::from_level(level)));
                        let packed = self.block_7z(block, how);
                        let bad = packed.is_err();
                        if tx.send(packed).is_err() || bad {
                            return;
                        }
                    }
                });
            }
            drop(tx);
            for packed in rx {
                let (block, empty) = packed?;
                seven.push_prepared_block(block).map_err(seven_io)?;
                for e in empty {
                    seven.push_archive_entry(e, None::<&[u8]>).map_err(seven_io)?;
                }
            }
            Ok(())
        })?;

        // big ones one after the other, each on all cores
        for f in list.iter().filter(|f| !f.md.is_dir() && f.md.len() > IN_MEMORY) {
            if !self.goes_on() {
                return Err(stopped());
            }
            self.taking_up(f);
            let Some(from) = self.or_open(f) else { continue };
            let (count, halt, over) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)), AtomicBool::new(false));
            let stored = f.is_packed();
            seven.set_content_methods(methods((!stored).then(|| {
                let mut o = Lzma2Options::from_level_mt(level, at_once as u32, size as u64);
                o.set_progress(count.clone());
                o.set_cancellation(halt.clone());
                o
            })));
            let mut from = Reading { job: self, item: f.item, from, counts: stored, failed: None };
            let done = std::thread::scope(|s| {
                // it's read long before it's packed, and only the library knows how far that is
                s.spawn(|| {
                    loop {
                        let last = over.load(Ordering::Acquire);
                        self.packed(f.item, count.swap(0, Ordering::Relaxed));
                        halt.store(self.cancelled(), Ordering::Relaxed);
                        if last {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                });
                let done = seven.push_archive_entry(entry_of(f), Some(&mut from)).map(|_| ()).map_err(seven_io);
                over.store(true, Ordering::Release);
                done
            });
            if self.cancelled() {
                return Err(stopped());
            }
            match from.failed {
                Some(e) => {
                    self.or_failed::<()>(f, Err(e));
                    // what was written of it goes, or it would be left behind the end
                    let end = (&out).stream_position()?;
                    out.set_len(end)?;
                }
                None => {
                    done?;
                    self.files_done.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        if self.cancelled() {
            return Err(stopped());
        }
        drop(seven.finish()?);
        Ok(out)
    }

    fn or_open(&self, f: &ToPack) -> Option<File> {
        match File::open(&f.path) {
            Ok(file) => Some(file),
            Err(e) => self.or_failed(f, Err(e)),
        }
    }

    /// Small files as one block, and those with nothing in them, which are in none.
    fn block_7z(&self, files: &[&ToPack], how: Vec<sevenz_rust2::EncoderConfiguration>) -> io::Result<(sevenz_rust2::PreparedBlock, Vec<sevenz_rust2::ArchiveEntry>)> {
        let (mut entries, mut readers, mut empty) = (Vec::new(), Vec::new(), Vec::new());
        for f in files {
            if !self.goes_on() {
                return Err(stopped());
            }
            self.taking_up(f);
            // all of it now: a file that fails halfway would take the others in the block with it
            let mut bytes = Vec::new();
            let read = File::open(&f.path).and_then(|mut file| fill(&mut file, &mut bytes, u64::MAX));
            if self.or_failed(f, read).is_none() {
                continue;
            }
            let mut e = entry_of(f);
            if bytes.is_empty() {
                e.has_stream = false;
                empty.push(e);
            } else {
                entries.push(e);
                readers.push(Reading { job: self, item: f.item, from: io::Cursor::new(bytes), counts: true, failed: None }.into());
            }
        }
        sevenz_rust2::prepare_block(Arc::new(how), entries, readers).map(|b| (b, empty)).map_err(seven_io)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::tests::scratch;
    use crate::archive::{self, Packing};

    const ALL: [&str; 7] = ["zip", "7z", "tar", "tar.gz", "tar.bz2", "tar.xz", "tar.zst"];

    fn run(kind: Kind, from: Vec<PathBuf>, to: PathBuf, packing: Packing) -> (Job, Vec<String>) {
        let mut job = Job::new(kind, from, Some(to));
        job.packing = packing;
        job.run(&|q| panic!("a question nobody expected: {q:?}"));
        let failed = job.progress().failed;
        (job, failed)
    }

    /// The program, when it's there, says that the archive is good.
    fn others_open(z: &Path, password: Option<&str>) {
        let name = z.to_string_lossy();
        let word = format!("-p{}", password.unwrap_or_default());
        let mut tries: Vec<(&str, Vec<&str>)> = ["7zz", "7z"].map(|p| (p, vec!["t", &word, &name])).into();
        if name.contains(".tar") {
            tries.push(("tar", vec!["-tf", &name]));
        } else if name.ends_with(".zip") && password.is_none() {
            tries.push(("unzip", vec!["-tq", &name]));
        }
        for (program, args) in tries {
            if let Ok(o) = std::process::Command::new(program).args(args).output() {
                // tar has no zstd of its own
                let said = String::from_utf8_lossy(&o.stderr).into_owned();
                assert!(o.status.success() || said.contains("zstd: Cannot exec"), "{program} {name}: {said}{}", String::from_utf8_lossy(&o.stdout));
            }
        }
    }

    fn noise(len: usize) -> Vec<u8> {
        let mut n = 1u32;
        (0..len)
            .map(|i| {
                n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                // half of it packs well
                if i / 4096 % 2 == 0 { (n >> 24) as u8 } else { (i / 4096) as u8 }
            })
            .collect()
    }

    #[test]
    fn every_format_comes_out_as_it_went_in() {
        let d = scratch("every");
        std::fs::create_dir_all(d.join("src/deep/empty")).unwrap();
        let long = format!("src/deep/{} ü.txt", "long ".repeat(30));
        let mut files = vec![("src/nothing.txt", Vec::new()), (long.as_str(), b"long".to_vec()), ("src/photo.jpg", noise(70_000)), ("src/big.bin", noise(IN_MEMORY as usize + 5_000_001)), ("src/film.mp4", noise(IN_MEMORY as usize + 9))];
        let many: Vec<String> = (0..300).map(|i| format!("src/deep/f{i}.txt")).collect();
        files.extend(many.iter().enumerate().map(|(i, n)| (n.as_str(), format!("text {i} ").repeat(i * 9).into_bytes())));
        for (name, bytes) in &files {
            std::fs::write(d.join(name), bytes).unwrap();
        }
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_001);
        File::options().write(true).open(d.join("src/photo.jpg")).unwrap().set_modified(old).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(d.join("src/photo.jpg"), std::os::unix::fs::PermissionsExt::from_mode(0o751)).unwrap();
        for (i, end) in ALL.iter().enumerate() {
            for password in [None, Some(if i == 0 { "pass word" } else { "pass wörd" })].into_iter().take(if i < 2 { 2 } else { 1 }) {
                let z = d.join(format!("{}.{end}", if password.is_some() { "locked" } else { "a" }));
                let (pack, failed) = run(Kind::Pack, vec![d.join("src")], z.clone(), Packing { strength: i % 3, password: password.map(Into::into) });
                assert_eq!(failed, Vec::<String>::new(), "{end}");
                let p = pack.progress();
                assert_eq!((p.files_done, p.files_total, p.bytes_done), (305, 305, p.bytes_total), "{end}");
                others_open(&z, password);
                if let Some(word) = password {
                    // a 7z doesn't even say what's in it
                    assert_eq!(archive::open(&z).is_err(), *end == "7z");
                    archive::set_password(&z, word);
                }
                let to = d.join("out");
                std::fs::create_dir(&to).unwrap();
                assert_eq!(run(Kind::Copy, vec![z.join("src")], to.clone(), Packing::default()).1, Vec::<String>::new(), "{end}");
                for (name, bytes) in &files {
                    assert!(std::fs::read(to.join(name)).unwrap() == *bytes, "{end}: {name}");
                }
                assert!(to.join("src/deep/empty").is_dir(), "{end}");
                let md = std::fs::metadata(to.join("src/photo.jpg")).unwrap();
                assert_eq!(md.modified().unwrap(), old, "{end}");
                #[cfg(unix)]
                assert_eq!(std::os::unix::fs::PermissionsExt::mode(&md.permissions()) & 0o777, 0o751, "{end}");
                std::fs::remove_dir_all(&to).unwrap();
                assert!(pack.can_undo() && run_undo(&pack).is_empty() && !z.exists(), "{end}");
            }
        }
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1, "nothing half done is left lying about");
        let _ = std::fs::remove_dir_all(d);
    }

    fn run_undo(job: &Job) -> Vec<String> {
        let undo = job.undo();
        undo.run(&|_| Answer::Cancel);
        undo.progress().failed
    }

    #[test]
    fn what_cant_be_packed_is_said_and_nothing_is_written_over() {
        let d = scratch("cant");
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::create_dir_all(d.join("other")).unwrap();
        for (name, text) in [("src/a.txt", "one"), ("other/a.txt", "two")] {
            std::fs::write(d.join(name), text).unwrap();
        }
        for end in ALL {
            // into the folder that's packed, with one that isn't there, and two of a name
            let z = d.join(format!("src/z.{end}"));
            let (_, failed) = run(Kind::Pack, vec![d.join("src"), d.join("gone"), d.join("src/a.txt"), d.join("other/a.txt")], z.clone(), Packing::default());
            assert_eq!(failed.len(), 1, "{end}: {failed:?}");
            let mut top = archive::open(&z).map_err(|p| p.say()).unwrap().top();
            top.sort();
            assert_eq!(top, ["a (2).txt", "a.txt", "src"], "{end}");
            assert!(archive::open(&z).map_err(|p| p.say()).unwrap().below("src/z").is_empty());
            let before = std::fs::read(&z).unwrap();
            assert_eq!(run(Kind::Pack, vec![d.join("other")], z.clone(), Packing::default()).1.len(), 1, "{end}: the name is taken");
            assert!(std::fs::read(&z).unwrap() == before);
            let (none, failed) = run(Kind::Pack, vec![d.join("gone")], d.join(format!("none.{end}")), Packing::default());
            assert_eq!((failed.len(), none.can_undo()), (1, false), "{end}");
            std::fs::remove_file(&z).unwrap();
        }
        assert_eq!(run(Kind::Pack, vec![d.join("src")], d.join("open.tar"), Packing { strength: 1, password: Some("x".into()) }).1.len(), 1, "never without the lock it was to get");
        assert_eq!(run(Kind::Pack, vec![d.join("src")], d.join("odd.zip"), Packing { strength: 1, password: Some("wörd".into()) }).1.len(), 1, "nor with one other programs can't open");
        assert_eq!((std::fs::read_dir(&d).unwrap().count(), std::fs::read_dir(d.join("src")).unwrap().count()), (2, 1));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn one_that_is_stopped_leaves_nothing() {
        let d = scratch("halt");
        std::fs::write(d.join("big.bin"), noise(60 << 20)).unwrap();
        for end in ALL {
            let mut job = Job::new(Kind::Pack, vec![d.join("big.bin")], Some(d.join(format!("z.{end}"))));
            job.packing.strength = 2;
            std::thread::scope(|s| {
                s.spawn(|| job.run(&|_| Answer::Cancel));
                while job.progress().bytes_done == 0 && !job.finished() {
                    std::thread::sleep(Duration::from_millis(1));
                }
                job.cancel();
                let asked = Instant::now();
                while !job.finished() {
                    std::thread::sleep(Duration::from_millis(1));
                }
                assert!(asked.elapsed() < Duration::from_secs(5), "{end} took {:?}", asked.elapsed());
            });
            assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1, "{end}");
        }
        let _ = std::fs::remove_dir_all(d);
    }

    /// A file that gets shorter while it's read, and one that can't be read to its end, don't spoil what's around them.
    #[test]
    fn a_file_that_shrinks_doesnt_spoil_the_tar() {
        let d = scratch("shrinks");
        std::fs::write(d.join("a.bin"), noise(300_000)).unwrap();
        let (job, unpacked) = (Job::new(Kind::Pack, vec![d.join("a.bin")], None), Unpacked::default());
        let mut from = Exact { job: &job, unpacked: &unpacked, item: 0, first: io::Cursor::new(vec![7; 10]), file: File::open(d.join("a.bin")).unwrap(), left: 400_000, short: None };
        let mut got = Vec::new();
        from.read_to_end(&mut got).unwrap();
        assert_eq!((got.len(), got[9], from.short.is_some()), (400_000, 7, true));
        assert!(got[300_010..].iter().all(|b| *b == 0));
        assert_eq!(unpacked.lock().unwrap().iter().map(|u| u.1).sum::<u64>(), 400_000);
        let _ = std::fs::remove_dir_all(d);
    }

    #[cfg(unix)]
    #[test]
    fn links_and_odd_names_get_in() {
        use std::os::unix::ffi::OsStrExt;
        let d = scratch("odd");
        std::fs::create_dir(d.join("src")).unwrap();
        // a Mac's disk takes no such names
        let odd: Vec<PathBuf> = [&b"bad\xff.txt"[..], b"bad\xfe.txt"].iter().filter(|_| cfg!(not(target_os = "macos"))).map(|n| Path::new("src").join(std::ffi::OsStr::from_bytes(n))).collect();
        for name in &odd {
            std::fs::write(d.join(name), "odd").unwrap();
        }
        std::fs::write(d.join("src/real.txt"), "real").unwrap();
        std::os::unix::fs::symlink("real.txt", d.join("src/link")).unwrap();
        for end in ALL {
            let z = d.join(format!("a.{end}"));
            let (job, failed) = run(Kind::Pack, vec![d.join("src")], z.clone(), Packing::default());
            assert_eq!(failed, Vec::<String>::new(), "{end}");
            assert_eq!(job.progress().bytes_done, job.progress().bytes_total, "{end}");
            let a = archive::open(&z).map_err(|p| p.say()).unwrap();
            assert_eq!(a.items.len(), 3 + odd.len(), "{end}: {:?}", a.items);
            // a tar keeps the link, the others what it leads to
            let link = a.items.iter().find(|f| f.path == "src/link").unwrap();
            assert_eq!(link.link.as_deref(), end.starts_with("tar").then_some("real.txt"), "{end}");
        }
        // in a tar each is as it is, whichever the disk names first, and also when it's chosen itself; twice the same can't be
        let mut all: Vec<PathBuf> = odd.iter().map(|n| d.join(n)).collect();
        all.extend(all.clone());
        all.push(d.join("src"));
        run(Kind::Pack, all, d.join("b.tar"), Packing::default());
        let mut t = tar::Archive::new(File::open(d.join("b.tar")).unwrap());
        let names: Vec<PathBuf> = t.entries().unwrap().map(|e| e.unwrap().path().unwrap().into_owned()).collect();
        assert!(odd.iter().all(|n| names.contains(n) && names.contains(&n.file_name().unwrap().into())), "{names:?}");
        assert_eq!(names.iter().collect::<std::collections::HashSet<_>>().len(), 3 + 3 * odd.len(), "{names:?}");
        let _ = std::fs::remove_dir_all(d);
    }
}
