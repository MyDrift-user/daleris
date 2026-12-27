//! Which copies of repositories are on this PC, for the browser that asks whether there's one: those that were seen in
//! Daleris, kept in a file, and those in the folder for projects. Only read as text, no git is run in them.

use super::*;
use crate::util::{esc, unesc};

/// As many are remembered.
const MOST_KEPT: usize = 500;
/// How far into the folder for projects it looks: server, owner and repository. And no longer or wider than this.
const DEEP: usize = 3;
const WIDE: usize = 3000;
const LOOK: Duration = Duration::from_secs(2);

static ONE: Mutex<()> = Mutex::new(());

fn file() -> Option<PathBuf> {
    Some(crate::util::log_dir()?.join("git-copies.txt"))
}

/// Keeps where a repository is, by the `same` of its address.
pub fn remember(top: &Path, key: &str) {
    if let Some(f) = file() {
        remember_in(&f, top, key);
    }
}

fn remember_in(file: &Path, top: &Path, key: &str) {
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let line = format!("{}\t{}", esc(top), esc(Path::new(key)));
    let before = std::fs::read_to_string(file).unwrap_or_default();
    if before.lines().any(|l| l == line) {
        return;
    }
    // what was at that place before isn't any more
    let place = &line[..line.find('\t').map_or(0, |i| i + 1)];
    let text: String = std::iter::once(line.as_str()).chain(before.lines().filter(|l| !l.starts_with(place))).take(MOST_KEPT).map(|l| format!("{l}\n")).collect();
    let done = file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| crate::util::write_safely(file, &text));
    if let Err(e) = done {
        log::warn!("where the repositories are can't be written down: {e}");
    }
}

/// Held while a repository is cloned, so that no other window begins the same. None when one has.
pub fn claim(key: &str) -> Option<Claim> {
    use sha2::{Digest, Sha256};
    let dir = crate::util::log_dir()?.join("git-clones");
    std::fs::create_dir_all(&dir).ok()?;
    let name: String = Sha256::digest(key.as_bytes()).iter().take(16).map(|b| format!("{b:02x}")).collect();
    let path = dir.join(name);
    let file = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(&path).ok()?;
    file.try_lock().ok()?;
    Some(Claim { _file: file, path })
}

pub struct Claim {
    _file: std::fs::File,
    path: PathBuf,
}

impl Drop for Claim {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Where a copy of the repository is.
pub fn find(key: &str, projects: &Path) -> Option<PathBuf> {
    find_in(&file()?, key, projects)
}

fn find_in(file: &Path, key: &str, projects: &Path) -> Option<PathBuf> {
    let kept = std::fs::read_to_string(file).unwrap_or_default();
    let seen = kept.lines().filter_map(|l| l.split_once('\t')).filter(|(_, k)| unesc(k).to_string_lossy() == key).map(|(p, _)| unesc(p));
    let name = |k: &str| k.rsplit('/').next().unwrap_or_default().to_string();
    // A server that's off isn't waited for. The address there can have a short name for the server, as people set them for
    // themselves, so the repository's own name has to do.
    let is_copy = |p: &PathBuf| !on_server(&p.to_string_lossy()) && remotes(p).is_some_and(|r| r.is_empty() || r.iter().any(|r| name(r) == name(key)));
    if let Some(p) = seen.into_iter().find(is_copy) {
        return Some(p);
    }
    if projects.as_os_str().is_empty() || on_server(&projects.to_string_lossy()) {
        return None;
    }
    let start = Instant::now();
    let mut todo = VecDeque::from([(projects.to_path_buf(), 0)]);
    let mut n = 0;
    while let Some((dir, deep)) = todo.pop_front() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            n += 1;
            if n > WIDE || start.elapsed() > LOOK {
                return None;
            }
            // links aren't followed, they may lead anywhere
            if !e.file_type().is_ok_and(|t| t.is_dir()) || e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            match remotes(&e.path()) {
                Some(r) if r.iter().any(|r| r == key) => return Some(e.path()),
                None if deep + 1 < DEEP => todo.push_back((e.path(), deep + 1)),
                _ => {}
            }
        }
    }
    None
}

/// The `same` of each remote's address. None where there's no repository.
fn remotes(top: &Path) -> Option<Vec<String>> {
    let dot = top.join(".git");
    std::fs::symlink_metadata(&dot).ok()?;
    if leads_away(top) {
        return None;
    }
    let words = |p: &Path| read_plain(p).ok().flatten().map(|b| String::from_utf8_lossy(&b).trim().to_string()).unwrap_or_default();
    let dir = words(&dot).strip_prefix("gitdir:").map_or(dot, |to| top.join(to.trim()));
    let common = words(&dir.join("commondir"));
    let config = words(&if common.is_empty() { dir } else { dir.join(common) }.join("config"));
    let mut in_remote = false;
    let mut out = Vec::new();
    for l in config.lines().map(str::trim) {
        if l.starts_with('[') {
            in_remote = l.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("[remote "));
        } else if let Some((_, v)) = l.split_once('=').filter(|(k, _)| in_remote && k.trim().eq_ignore_ascii_case("url")) {
            out.extend(same(v.trim().trim_matches('"')));
        }
    }
    Some(out)
}

/// Something a website has a page about and the copy hasn't got, as it's checked out.
#[derive(Debug, Clone, PartialEq)]
pub struct Gone {
    pub path: String,
    /// the branch or commit the page was about
    pub wanted: String,
    /// what's checked out
    pub here: String,
}

/// The branch and the path in the end of a page's address, where nothing says where one stops: the longest branch there
/// is, or else as far as the first slash.
fn split_page(branches: &[Branch], wanted: &str, path: &str) -> (String, String) {
    let whole = format!("{wanted}/{path}");
    let fits = |b: &&Branch| whole.strip_prefix(b.name.as_str()).is_some_and(|r| r.starts_with('/'));
    match branches.iter().filter(fits).max_by_key(|b| b.name.len()) {
        Some(b) => (b.name.clone(), whole[b.name.len() + 1..].to_string()),
        None => (wanted.to_string(), path.to_string()),
    }
}

impl Git {
    /// Where in a copy the item of a page is, or the nearest folder there is, with what's missing then.
    pub fn of_page(&self, top: &Path, wanted: &str, path: &str) -> (PathBuf, Option<Gone>) {
        let never = AtomicBool::new(false);
        let known = self.know(top, &never).ok();
        let branches = known.as_ref().and_then(|k| self.branches(k).ok()).unwrap_or_default();
        let (wanted, path) = split_page(&branches, wanted, path);
        let at = item(top, &path);
        if at == path.split('/').filter(|p| !p.is_empty()).fold(top.to_path_buf(), |d, p| d.join(p)) {
            return (at, None);
        }
        let here = known.and_then(|k| {
            let ask = |args: &[&str]| {
                let mut c = self.command(top, Some(&k.place));
                c.args(args);
                output(c, None, QUICK, &never).ok().map(|o| text(&o).trim().to_string())
            };
            ask(&["symbolic-ref", "--quiet", "--short", "HEAD"]).or_else(|| ask(&["rev-parse", "--short", "HEAD"]))
        });
        (at, Some(Gone { path, wanted, here: here.unwrap_or_default() }))
    }
}

/// The item `path` in a copy, as a website names it: only ever something in there, or as much of the way as there is.
pub fn item(top: &Path, path: &str) -> PathBuf {
    let mut at = top.to_path_buf();
    for p in path.split('/').filter(|p| !p.is_empty()) {
        let odd = p == "." || p == ".." || p.contains(['\\', '\0']) || cfg!(windows) && p.contains([':', '*', '?', '"', '<', '>', '|']) || p.eq_ignore_ascii_case(".git");
        let next = at.join(p);
        // through no link: that can lead out of it, on Windows to a server
        if odd || !at.symlink_metadata().is_ok_and(|m| m.is_dir()) || next.symlink_metadata().is_err() {
            break;
        }
        at = next;
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_leads_to_its_item_or_as_near_as_there_is() {
        let Some(r) = super::super::tests::Repo::new("page") else { return };
        r.write("src/a.rs", "x");
        r.write("x/src/deep/b.rs", "x");
        r.commit("one");
        r.git(&["branch", "feature/x"]);
        r.git(&["update-ref", "refs/remotes/origin/fix/there", "HEAD"]);
        r.git(&["config", "remote.origin.url", "https://example.org/a/b"]);
        let of = |wanted: &str, path: &str| {
            let (at, gone) = r.git.of_page(&r.top, wanted, path);
            (at.strip_prefix(&r.top).unwrap().to_string_lossy().replace('\\', "/"), gone.map(|g| (g.path, g.wanted, g.here)))
        };
        let gone = |p: &str, w: &str| Some((p.to_string(), w.to_string(), "main".to_string()));
        assert_eq!(of("main", "src/a.rs"), ("src/a.rs".into(), None));
        assert_eq!(of("feature", "x/src/a.rs"), ("src/a.rs".into(), None), "not the folder x");
        assert_eq!(of("fix", "there/src"), ("src".into(), None), "one that's only on the server");
        assert_eq!(of("feature", "x/src/new/c.rs"), ("src".into(), gone("src/new/c.rs", "feature/x")));
        assert_eq!(of("1234abc", "../../etc/passwd"), ("".into(), gone("../../etc/passwd", "1234abc")));
        assert_eq!(r.git.look(&r.top, None, None, true, None, &AtomicBool::new(false)).status.unwrap().head.name(), "main", "nothing was switched");
    }

    #[test]
    fn copies_are_found_by_any_form_of_their_address() {
        let base = std::env::temp_dir().join(format!("daleris-copies-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = |at: &str, url: &str| {
            let top = base.join(at);
            std::fs::create_dir_all(top.join(".git")).unwrap();
            std::fs::write(top.join(".git/config"), format!("[core]\n\turl = https://example.org/not/this\n[remote \"origin\"]\n\turl = {url}\n[branch \"main\"]\n\tremote = origin\n")).unwrap();
            top
        };
        let (file, projects) = (base.join("state/copies.txt"), base.join("projects"));
        let find = |url: &str| find_in(&file, &same(url).unwrap(), &projects);
        let a = repo("projects/a", "git@Example.org:owner/a.git");
        let deep = repo("projects/example.org/owner/deep", "https://me:secret@example.org/owner/deep");
        repo("projects/one/two/three/four", "https://example.org/owner/four");
        let away = repo("elsewhere/away", "work:away");
        assert_eq!(find("https://example.org/Owner/A"), Some(a.clone()));
        assert_eq!(find("ssh://git@example.org:22/owner/deep.git"), Some(deep));
        assert_eq!((find("https://example.org/owner/four"), find("https://example.org/not/this"), find("https://other.example/owner/a")), (None, None, None));
        // seen before, and by a short name for the server
        let key = same("https://example.org/owner/away").unwrap();
        remember_in(&file, &away, &key);
        remember_in(&file, &away, &key);
        assert_eq!(std::fs::read_to_string(&file).unwrap().lines().count(), 1);
        assert_eq!(find("git@example.org:owner/away"), Some(away.clone()));
        // gone, or another one there
        std::fs::remove_dir_all(&away).unwrap();
        assert_eq!(find("git@example.org:owner/away"), None);
        repo("elsewhere/away", "https://example.org/owner/other");
        assert_eq!(find("git@example.org:owner/away"), None);
        assert!(!std::fs::read_to_string(&file).unwrap().contains("secret"));
        // what a website names is in there, or it's as far as the way goes
        std::fs::create_dir_all(a.join("src/in")).unwrap();
        std::fs::write(a.join("src/main.rs"), "").unwrap();
        for (path, want) in [("src/main.rs", "src/main.rs"), ("/src//in/", "src/in"), ("src/gone/x", "src"), ("../../elsewhere", ""), ("src/../../x", "src"), (".git/config", ""), ("", ""), ("src/main.rs/x", "src/main.rs"), (r"src\main.rs", "")] {
            assert_eq!(item(&a, path), if want.is_empty() { a.clone() } else { a.join(want) }, "{path}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc", a.join("out")).unwrap();
            assert_eq!(item(&a, "out/passwd"), a.join("out"), "the link itself, and nothing behind it");
        }
        let _ = std::fs::remove_dir_all(&base);
    }
}
