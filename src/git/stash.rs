//! Stashes: changes put aside, each with the branch it was made on, and what takes some around a switch or a pull.
//!
//! So that none is lost:
//!
//! - One is always meant by its commit. Git takes them off its list by number only, and the numbers move when a terminal
//!   makes another one, so it's looked at before and after, and what went by mistake is put back (`Work::take_off`).
//! - One is only taken off once all of it is back. What git would do by halves, or over a file that's there, is looked for
//!   first (`Work::bring_back`).
//! - What takes several steps says where things are when one of them doesn't work out.
//!
//! Bringing one back merges, and a repository can name a program for that. It isn't run: git's own way is taken instead.

use std::collections::HashSet;

use super::sync::{all_free, shown, some_of, there_already, LONG};
use super::*;
use crate::i18n::tr;

/// None of this is ended halfway.
static NEVER: AtomicBool = AtomicBool::new(false);

/// What stands around the branch in the message of one that was made because its branch was left. Every Git client shows
/// it, so it's a sentence.
const LEFT: (&str, &str) = ("Daleris kept this when ", " was left"); // i18n-ignore: the same whatever the language

#[derive(Debug, Clone, PartialEq)]
pub struct Stash {
    /// its commit
    pub id: String,
    /// where it was made, None when that was no branch or nobody knows
    pub branch: Option<String>,
    /// empty when nobody gave it one
    pub name: String,
    /// made because the branch was left, to come back with it
    pub by_itself: bool,
    /// in seconds since 1970
    pub at: u64,
    /// the commit it was made on, what was staged, and the new files when there were any
    parents: Vec<String>,
    /// as it stands on git's list
    message: String,
}

impl Stash {
    fn read(line: &str) -> Stash {
        let mut f = line.splitn(4, '\x1f').map(str::to_string);
        let mut next = || f.next().unwrap_or_default();
        let (id, parents, at, message) = (next(), next(), next(), next());
        let (branch, name) = match message.strip_prefix("WIP on ") { // i18n-ignore: git's words
            Some(r) => (r.split_once(": ").map(|r| r.0), ""),
            None => message.strip_prefix("On ").and_then(|r| r.split_once(": ")).map_or((None, &message[..]), |(b, n)| (Some(b), n)), // i18n-ignore: git's words
        };
        let (branch, name) = match branch {
            Some("(no branch)") => (None, name), // i18n-ignore: git's words
            // a sentence of somebody's own that begins alike
            Some(b) if b.contains(' ') || b.is_empty() => (None, &message[..]),
            b => (b, name),
        };
        let left = name.strip_prefix(LEFT.0).and_then(|n| n.strip_suffix(LEFT.1));
        Stash {
            id,
            branch: left.or(branch).map(str::to_string),
            name: if left.is_some() { String::new() } else { name.to_string() },
            by_itself: left.is_some(),
            at: at.parse().unwrap_or(0),
            parents: parents.split_whitespace().map(str::to_string).collect(),
            message,
        }
    }

    /// Whether it's one of that branch's. `old`: git before 2.36 wrote down only what's after the last slash of its name.
    pub fn is_of(&self, branch: &str, old: bool) -> bool {
        self.branch.as_deref().is_some_and(|b| b == branch || (old && !self.by_itself && branch.rsplit('/').next() == Some(b)))
    }
}

/// A file a stash has a change of.
#[derive(Debug, Clone, PartialEq)]
pub struct Kept {
    /// from the repository's folder on
    pub path: Vec<u8>,
    /// `NEW`, `CHANGED`, or 0 when it's gone
    pub mark: u8,
    /// git didn't know it
    loose: bool,
}

/// What there is to do with one.
#[derive(Debug, Clone, PartialEq)]
pub enum Aside {
    /// makes one, with a name or without
    Put(String),
    /// brings it back and takes it off the list
    Back(String),
    /// brings it back and keeps it
    Copy(String),
    Delete(String),
}

/// What becomes of changes when the branch is switched.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Changes {
    /// they stay in the folder, and git refuses when that would lose one
    Stay,
    /// into a stash
    Stash,
    /// into a stash, and out of it on the other branch
    Along,
    /// into a stash that comes back with its branch, as the one of the other branch does now
    WithBranch,
}

/// It went well, but there's something to know.
#[derive(Debug, PartialEq)]
pub struct Say {
    pub title: String,
    pub text: String,
}

fn say(title: &str, text: String) -> Result<Option<Say>, Stop> {
    Ok(Some(Say { title: title.into(), text }))
}

impl Git {
    /// All of them, the latest first. Their place in it is the number git has for each.
    pub(super) fn stashes(&self, k: &Known, stop: &AtomicBool) -> Result<Vec<Stash>, Fail> {
        // a run of git takes a moment, and most repositories have none
        let there = |f: &str| k.place.common.join(f).symlink_metadata().is_ok();
        if !there("logs/refs/stash") && !there("reftable") {
            return Ok(Vec::new());
        }
        let mut c = self.command(&k.place.top, Some(&k.place));
        c.args(["stash", "list", "-z", "--format=%H%x1f%P%x1f%ct%x1f%gs"]);
        let out = output(c, None, QUICK, stop)?;
        Ok(String::from_utf8_lossy(&out).split('\0').filter(|l| !l.is_empty()).map(Stash::read).collect())
    }

    /// What's in each of them.
    pub fn in_stashes(&self, k: &Known, which: &[Stash]) -> Result<Vec<Vec<Kept>>, Fail> {
        if which.is_empty() {
            return Ok(Vec::new());
        }
        let mut c = self.command(&k.place.top, Some(&k.place));
        c.args(["-c", "log.showRoot=true", "-c", "log.follow=false", "log", "--no-walk=unsorted", "--stdin", "-z", "-m", "--first-parent", "--name-status", "--no-renames"]);
        c.args(["--no-ext-diff", "--no-textconv", "--no-relative", "--no-show-signature", "--no-decorate", "--no-notes", "--no-color", "--format==%H"]);
        // the new files are a commit of their own
        let ask: String = which.iter().flat_map(|s| [Some(&s.id), s.parents.get(2)]).flatten().map(|id| format!("{id}\n")).collect();
        let out = output(c, Some(ask.into_bytes()), STATUS, &NEVER)?;
        let mut found: HashMap<String, Vec<(u8, Vec<u8>)>> = HashMap::new();
        let (mut id, mut letter) = (String::new(), None);
        for part in out.split(|b| *b == 0) {
            if let Some(l) = letter.take() {
                found.entry(id.clone()).or_default().push((l, part.to_vec()));
                continue;
            }
            let part = part.strip_prefix(b"\n").unwrap_or(part);
            match part.strip_prefix(b"=") {
                Some(i) => id = String::from_utf8_lossy(i).into_owned(),
                None => letter = part.first().copied(),
            }
        }
        let of = |id: Option<&String>, loose: bool| {
            let all = id.and_then(|i| found.get(i)).map(Vec::as_slice).unwrap_or_default();
            all.iter().map(move |(l, path)| Kept { path: path.clone(), loose, mark: if *l == b'A' { NEW } else if *l == b'D' { 0 } else { CHANGED } }).collect::<Vec<_>>()
        };
        Ok(which.iter().map(|s| [of(Some(&s.id), false), of(s.parents.get(2), true)].concat()).collect())
    }

    /// Everything about stashes that changes files goes through what this gives.
    fn work(&self, top: &Path, trusted: Option<&str>, trusted_net: Option<&str>) -> Result<Work<'_>, Stop> {
        let k = self.ready(top, trusted, &NEVER)?;
        // what's missing in a partial copy is fetched now
        let partial = k.value("extensions.partialclone").is_some();
        if partial {
            k.may_go(trusted_net)?;
        }
        let mut set: Vec<(String, &str)> = Vec::new();
        for (key, _) in k.values.iter().filter(|(key, _)| key.starts_with("merge.") && key.ends_with(".driver")) {
            set.push((key.clone(), "git merge-file -q --marker-size=%L %A %O %B || exit 1")); // i18n-ignore: a command
        }
        // stashes aren't made of submodules, but git would look into them, by a configuration nobody has looked at
        set.push(("diff.ignoreSubmodules".into(), "all"));
        let modules = match read_plain(&top.join(".gitmodules")) {
            Ok(Some(b)) => self.config(&b, &["--list"], &NEVER)?,
            Ok(None) => Vec::new(),
            Err(e) => return Err(Stop::Said(e.to_string())),
        };
        for (key, _) in k.values.iter().chain(&modules) {
            if let Some(name) = key.strip_prefix("submodule.").and_then(|r| r.rsplit_once('.')).map(|r| r.0) {
                set.push((format!("submodule.{name}.ignore"), "all"));
            }
        }
        set.sort();
        set.dedup();
        if let Some((key, _)) = set.iter().find(|(key, _)| key.contains(['=', '\n'])) {
            return Err(Stop::Said(trf!("This repository has a setting that can't be kept in check: {name}", name = shown(key.as_bytes()))));
        }
        let set = set.into_iter().map(|(key, value)| format!("{key}={value}")).collect();
        Ok(Work { git: self, k, partial, set })
    }

    pub fn stash(&self, top: &Path, what: &Aside, trusted: Option<&str>, trusted_net: Option<&str>) -> Result<Option<Say>, Stop> {
        let w = self.work(top, trusted, trusted_net)?;
        let find = |id: &str| w.list()?.into_iter().find(|s| s.id == id).ok_or_else(|| Stop::Said(tr("This stash isn't there any more.").into()));
        match what {
            // git writes it down like that
            Aside::Put(name) => match w.put_aside(&name.split_whitespace().collect::<Vec<_>>().join(" "))? {
                Some(_) => Ok(None),
                None => say(tr("Nothing was stashed"), tr("There are no changes here that Git can stash.").into()),
            },
            Aside::Back(id) => w.bring_back(&find(id)?, false),
            Aside::Copy(id) => w.bring_back(&find(id)?, true),
            Aside::Delete(id) => w.take_off(id).map(|()| None),
        }
    }

    /// Switches, and does with the changes there are what's said.
    pub fn switch_with(&self, top: &Path, to: &To, changes: Changes, trusted: Option<&str>, trusted_net: Option<&str>) -> Result<Option<Say>, Stop> {
        let switch = || self.switch(top, to, trusted, trusted_net);
        // no file changes for a new one, so everything comes along
        let To::Branch(Branch { name, remote }) = to else { return switch().map(|()| None) };
        if changes == Changes::Stay {
            return match switch() {
                Err(Stop::InTheWay { text, .. }) => {
                    let goal = remote.as_ref().map_or_else(|| format!("refs/heads/{name}"), |r| format!("refs/remotes/{r}/{name}"));
                    let along = self.work(top, trusted, trusted_net).and_then(|w| w.comes_along(&goal)).unwrap_or(false);
                    Err(Stop::InTheWay { text, along })
                }
                r => r.map(|()| None),
            };
        }
        let w = self.work(top, trusted, trusted_net)?;
        let mine = if changes == Changes::WithBranch {
            let head = self.status(&w.k, false, &NEVER)?.head;
            match head.branch.filter(|_| head.commit.is_some()) {
                Some(b) => w.put_aside(&format!("{}{b}{}", LEFT.0, LEFT.1))?,
                None => None,
            }
        } else {
            w.put_aside("")?
        };
        if let Err(why) = switch() {
            return Err(w.undo(mine, why));
        }
        // it's switched from here on, whatever comes
        let back = || {
            let w = self.work(top, trusted, trusted_net)?;
            match (changes, mine) {
                (Changes::Along, Some(s)) => w.bring_back(&s, false),
                (Changes::WithBranch, _) => {
                    let Some(s) = w.list()?.into_iter().find(|s| s.by_itself && s.branch.as_ref() == Some(name)) else { return Ok(None) };
                    match w.why_not(&s)? {
                        Some(why) => Err(Stop::Said(why)),
                        None => w.bring_back(&s, false),
                    }
                }
                _ => Ok(None),
            }
        };
        back().or_else(|why| say(&trf!("You're on {branch}, but the changes are still in their stash", branch = plain(name)), why.words()))
    }

    /// Fetches, stashes what's changed, goes forward and brings it back.
    pub fn pull_around(&self, top: &Path, trusted: Option<&str>, trusted_net: Option<&str>, stop: &AtomicBool, tell: impl FnMut(Told) + Send + Clone + 'static) -> Result<Option<Say>, Stop> {
        // the only part that takes long, while nothing has changed yet
        self.step(top, Step::Fetch, trusted, trusted_net, false, stop, tell)?;
        let w = self.work(top, trusted, trusted_net)?;
        let mine = w.put_aside("")?;
        if let Err(why) = self.forward(top, || w.command(), &NEVER) {
            return Err(w.undo(mine, why));
        }
        let Some(s) = mine else { return Ok(None) };
        let back = || self.work(top, trusted, trusted_net)?.bring_back(&s, false);
        back().or_else(|why| say(tr("Pulled, but your changes are still in their stash"), why.words()))
    }
}

/// Where the path of each folder on the way to a file ends, and its own.
fn ends(path: &[u8]) -> impl Iterator<Item = usize> + '_ {
    path.iter().enumerate().filter(|(_, b)| **b == b'/').map(|(i, _)| i).chain([path.len()])
}

/// Git at work on the files of a repository, with everything in it held back that would run something.
struct Work<'a> {
    git: &'a Git,
    k: Known,
    partial: bool,
    set: Vec<String>,
}

impl Work<'_> {
    fn command(&self) -> Command {
        let (top, place) = (&self.k.place.top, Some(&self.k.place));
        let mut c = if self.partial { self.git.out(top, place, false) } else { self.git.command(top, place) };
        // git names all there is with a pattern when it cleans up after stashing
        c.env_remove("GIT_LITERAL_PATHSPECS");
        for s in &self.set {
            c.arg("-c").arg(s);
        }
        c
    }

    fn ask(&self, args: &[&str]) -> Result<Vec<u8>, Fail> {
        let mut c = self.command();
        c.args(args);
        output(c, None, LONG, &NEVER)
    }

    fn list(&self) -> Result<Vec<Stash>, Fail> {
        self.git.stashes(&self.k, &NEVER)
    }

    /// How things are, when they're so that something can be stashed or brought back.
    fn state(&self) -> Result<Status, Stop> {
        let s = self.git.status(&self.k, false, &NEVER)?;
        let no = if s.head.commit.is_none() {
            tr("There's no commit here yet, and a stash is made on one. Make the first commit, then it works.")
        } else if s.marks.values().any(|m| m & CONFLICT != 0) {
            tr("There are files in conflict here. Solve that first, in a Git client or a terminal.")
        } else if s.head.doing.is_some_and(|d| d != Doing::Bisect) {
            // git would forget about the merge
            tr("Something begun here isn't finished, such as a merge. Finish it or give it up first, in a Git client or a terminal.")
        } else {
            return Ok(s);
        };
        Err(Stop::Said(no.into()))
    }

    /// Has git look again at files that it takes for changed by their size, while in its eyes nothing in them is: those an
    /// editor wrote with other line ends, where git changes these itself, as on Windows. It would refuse to touch them.
    /// Whether there were any.
    fn settle(&self, now: &Status) -> Result<bool, Fail> {
        if !now.marks.values().any(|m| m & CHANGED != 0) {
            return Ok(false);
        }
        let list = |args: &[&str]| Ok(self.ask(args)?.split(|b| *b == 0).filter(|p| !p.is_empty()).map(<[u8]>::to_vec).collect::<HashSet<_>>());
        let changed = list(&["diff", "--name-only", "-z", "--no-ext-diff", "--no-textconv", "--no-relative"])?;
        let same: Vec<Vec<u8>> = list(&["diff-files", "--name-only", "-z"])?.difference(&changed).cloned().collect();
        if same.is_empty() {
            return Ok(false);
        }
        let mut c = self.command();
        c.args(["update-index", "-z", "--stdin"]);
        output(c, Some(same.iter().flat_map(|p| [&p[..], b"\0"].concat()).collect()), LONG, &NEVER)?;
        Ok(true)
    }

    /// The same as `state`, with nothing taken for changed that isn't.
    fn settled(&self) -> Result<Status, Stop> {
        let s = self.state()?;
        if self.settle(&s)? { self.state() } else { Ok(s) }
    }

    /// New files, without those that are ignored. A repository in the folder is none: git leaves it where it is.
    fn untracked(&self) -> Result<Vec<Vec<u8>>, Fail> {
        if self.k.tracked_only() {
            return Ok(Vec::new());
        }
        let out = self.ask(&["ls-files", "--others", "--exclude-standard", "-z"])?;
        Ok(out.split(|b| *b == 0).filter(|p| !p.is_empty() && !p.ends_with(b"/")).map(<[u8]>::to_vec).collect())
    }

    /// Makes one of all that's changed. None when there's nothing. `name` is empty for none.
    fn put_aside(&self, name: &str) -> Result<Option<Stash>, Stop> {
        let now = self.state()?;
        let (before, new) = (self.list()?, self.untracked()?);
        let changed = self.ask(&["diff", "--name-status", "-z", "--no-renames", "--no-ext-diff", "--no-textconv", "HEAD"])?;
        let changed: Vec<&[u8]> = changed.split(|b| *b == 0).collect();
        // git's letter for each, and the path
        let changed: Vec<(&[u8], &[u8])> = changed.chunks_exact(2).map(|c| (c[0], c[1])).collect();
        // git would make one with nothing in it for other line ends alone, or for a repository in the folder
        if new.is_empty() && !now.staged && changed.is_empty() {
            self.settle(&now)?;
            return Ok(None);
        }
        let instead = self.instead(&changed, &new)?;
        if !instead.is_empty() {
            return Err(Stop::Said(format!("{}\n\n{}", tr("These are where a file from the last commit was, and a stash can't hold both. Commit them, or move or rename them first:"), some_of(&instead))));
        }
        all_free(&self.k.place.top, changed.iter().map(|c| c.1).chain(new.iter().map(Vec::as_slice)))?;
        let head = now.head;
        let mut args = vec!["stash", "push"];
        if !new.is_empty() {
            args.push("--include-untracked");
        }
        if !name.is_empty() {
            args.extend(["-m", name]);
        }
        let done = self.ask(&args);
        // a terminal can have made one in the meantime
        let ours = |s: &Stash| {
            let named = if name.is_empty() { s.message.starts_with("WIP on ") } else { s.message.split_once(": ").is_some_and(|m| m.1 == name) }; // i18n-ignore: git's words
            named && s.parents.first() == head.commit.as_ref() && !before.iter().any(|b| b.id == s.id)
        };
        let mine = self.list()?.into_iter().find(ours);
        match (done, mine) {
            (Ok(_), mine) => Ok(mine),
            // it's on the list before the first file is touched
            (Err(why), Some(_)) => Err(Stop::Said(format!("{}\n\n{}", tr("Everything is in a stash, but Git couldn't take all of it out of the folder:"), Stop::from(why).words()))),
            (Err(why), None) => Err(why.into()),
        }
    }

    /// What git doesn't know where it would put back a file that's gone: a new file of its name, or a folder there, or a
    /// file where its folder was. A stash with both couldn't be brought back, and what's ignored would be lost.
    fn instead(&self, changed: &[(&[u8], &[u8])], new: &[Vec<u8>]) -> Result<Vec<String>, Fail> {
        let gone: HashSet<Box<[u8]>> = changed.iter().filter(|c| c.0 == b"D").map(|c| key(c.1)).collect();
        let mut found: Vec<String> = new.iter().filter(|p| gone.contains(&key(p))).map(|p| shown(p)).collect();
        let mut places = Vec::new();
        for (_, path) in changed.iter().filter(|c| matches!(c.0, b"D" | b"T")) {
            for end in ends(path) {
                let at = os(&path[..end]);
                let Ok(m) = self.k.place.top.join(&at).symlink_metadata() else { break };
                if m.is_dir() && end == path.len() && self.k.place.top.join(&at).join(".git").exists() {
                    // a repository, which git says nothing of here and would take away
                    found.push(shown(path));
                } else if m.is_dir() == (end == path.len()) && !places.contains(&at) {
                    places.push(at);
                }
                if !m.is_dir() {
                    break;
                }
            }
        }
        if !places.is_empty() {
            // also those that are ignored
            let mut c = self.command();
            c.env("GIT_LITERAL_PATHSPECS", "1").args(["ls-files", "--others", "-z", "--"]).args(places);
            found.extend(output(c, None, LONG, &NEVER)?.split(|b| *b == 0).filter(|p| !p.is_empty()).map(shown));
        }
        Ok(found)
    }

    /// Brings one back, and takes it off the list once all of it is there, unless it's to be kept.
    fn bring_back(&self, s: &Stash, keep: bool) -> Result<Option<Say>, Stop> {
        let now = self.settled()?;
        let [base, index, new @ ..] = &s.parents[..] else { return Err(Stop::Said(tr("This isn't a stash that Git made.").into())) };
        for commit in std::iter::once(&s.id).chain(new) {
            self.git.look_over(|| self.command(), commit, &NEVER)?;
        }
        // git would bring back a part of it and then stop at these
        let files = self.git.in_stashes(&self.k, std::slice::from_ref(s))?.pop().unwrap_or_default();
        let changed: Vec<String> = files.iter().filter(|f| !f.loose && now.mark(&f.path) & CHANGED != 0).map(|f| shown(&f.path)).collect();
        if !changed.is_empty() {
            return Err(Stop::Said(format!("{}\n\n{}", tr("These files have changes here too. Commit or stash those first:"), some_of(&changed))));
        }
        let there = self.in_the_way(&files, true)?;
        if !there.is_empty() {
            return Err(Stop::Said(there_already(&there)));
        }
        all_free(&self.k.place.top, files.iter().map(|f| &f.path))?;
        let trees = self.ask(&["rev-parse", &format!("{base}^{{tree}}"), &format!("{index}^{{tree}}")])?;
        let staged = String::from_utf8_lossy(&trees).lines().collect::<HashSet<_>>().len() > 1;
        let mut args = vec!["stash", "apply", "--quiet"];
        // with something staged here already, git would forget what that was
        let mut all = !staged || !now.staged;
        if staged && all {
            args.push("--index");
        }
        args.push(&s.id);
        let mut done = self.ask(&args);
        if matches!(&done, Err(Fail::Said(why)) if why.contains("without --index")) { // i18n-ignore: git's words
            all = false;
            done = self.ask(&["stash", "apply", "--quiet", &s.id]);
        }
        if let Err(why) = done {
            let both = self.ask(&["ls-files", "--unmerged", "-z"])?;
            let mut both: Vec<String> = both.split(|b| *b == 0).filter_map(|l| Some(shown(&l[l.iter().position(|b| *b == b'\t')? + 1..]))).collect();
            both.dedup();
            if !both.is_empty() {
                let text = tr("These files were changed on both sides, and have both versions in them now. Choose what stays. The stash is still there, so delete it once you're done:");
                return say(tr("Brought back, with conflicts"), format!("{text}\n\n{}", some_of(&both)));
            }
            let mut text = format!("{}\n\n{}", Stop::from(why).words(), tr("Nothing is lost: the stash is still there."));
            let part = self.in_the_way(&files, false)?;
            if !part.is_empty() {
                text += &format!("\n\n{}\n\n{}", tr("These new files from it are in the folder now:"), some_of(&part));
            }
            return Err(Stop::Said(text));
        }
        if !all {
            return say(tr("Brought back, but nothing is staged"), tr("The changes are here again, but not which of them were staged. The stash still knows, so it's still there.").into());
        }
        if !keep {
            if let Err(why) = self.take_off(&s.id) {
                return say(tr("Brought back, but the stash is still there"), why.words());
            }
        }
        Ok(None)
    }

    /// What's in the folder where a file of a stash would go, and isn't git's to change. Files that are ignored by now
    /// would go without a word. Only the new files of it, unless `all`.
    fn in_the_way(&self, files: &[Kept], all: bool) -> Result<Vec<String>, Fail> {
        let out = self.ask(&["ls-files", "-z"])?;
        let mut tracked: HashSet<Box<[u8]>> = HashSet::new();
        for p in out.split(|b| *b == 0).filter(|p| !p.is_empty()) {
            let mut at = Some(p);
            // with the folders it's in
            while let Some(p) = at.filter(|p| tracked.insert(key(p))) {
                at = parent(p);
            }
        }
        let mut found = Vec::new();
        for f in files.iter().filter(|f| f.mark != 0 && (f.loose || all)) {
            for end in ends(&f.path) {
                let at = &f.path[..end];
                let Ok(m) = self.k.place.top.join(os(at)).symlink_metadata() else { break };
                // a submodule stays where it is
                let module = || m.is_dir() && self.k.place.top.join(os(at)).join(".git").exists();
                if (end == f.path.len() || !m.is_dir()) && (f.loose || !(tracked.contains(&key(at)) || module())) {
                    found.push(shown(at));
                }
                if !m.is_dir() {
                    break;
                }
            }
        }
        found.dedup();
        Ok(found)
    }

    /// Takes one off the list, and no other.
    fn take_off(&self, id: &str) -> Result<(), Stop> {
        let count = |all: &[Stash], id: &str| all.iter().filter(|s| s.id == id).count();
        let mut why = None;
        for _ in 0..3 {
            let before = self.list()?;
            let Some(n) = before.iter().position(|s| s.id == id) else { return Ok(()) };
            let done = self.ask(&["stash", "drop", &format!("stash@{{{n}}}")]);
            let after = self.list()?;
            let gone = count(&after, id) < count(&before, id);
            // git says which one it was
            let said = done.as_ref().ok().and_then(|d| String::from_utf8_lossy(d).trim_end().strip_suffix(')')?.rsplit_once('(').map(|d| d.1.to_string()));
            let mut lost: Vec<&str> = match &said {
                Some(other) if other != id => vec![other],
                // one too many is better than one that's missing
                _ if !gone => before.iter().rev().map(|s| s.id.as_str()).collect(),
                _ => Vec::new(),
            };
            lost.retain(|l| *l != id && count(&after, l) == 0);
            let mut again = HashSet::new();
            for l in lost.into_iter().filter(|l| again.insert(l.to_string())) {
                let message = match before.iter().find(|s| s.id == l) {
                    Some(s) => s.message.clone(),
                    None => String::from_utf8_lossy(&self.ask(&["log", "-1", "--format=%s", l]).unwrap_or_default()).trim().to_string(),
                };
                if self.ask(&["stash", "store", "-m", &message, l]).is_err() {
                    let command = format!("git stash store {l}"); // i18n-ignore: a command
                    return Err(Stop::Said(trf!("Another stash went off the list at the same moment and couldn't be put back. In a terminal, this does it: {command}", command = command)));
                }
            }
            if gone {
                return Ok(());
            }
            why = done.err();
        }
        Err(why.map_or_else(|| Stop::Said(tr("Something else is changing the stashes here right now, so this one was left alone.").into()), Stop::from))
    }

    /// A step after the stash didn't work out: all as it was before, or where it is now.
    fn undo(&self, mine: Option<Stash>, why: Stop) -> Stop {
        let mut why = match why {
            // what could be done about it was just done
            Stop::InTheWay { text, .. } => Stop::Said(text),
            w => w,
        };
        let Some(s) = mine else { return why };
        let left = match self.bring_back(&s, false) {
            Ok(None) => return why,
            Ok(Some(s)) => format!("{}\n\n{}", s.title, s.text),
            Err(e) => format!("{}\n\n{}", tr("Your changes are still in their stash:"), e.words()),
        };
        why = Stop::Said(format!("{}\n\n{left}", why.words()));
        why
    }

    /// Whether the changes of `stash`, made on the commit `base`, go onto `goal` without a conflict. Tried without a file
    /// being touched. No when git is too old to tell (before 2.38).
    fn fits(&self, stash: &str, base: &str, goal: &str) -> bool {
        // what git merges from is where both have come from, so this has the files of the one and the past of the other
        let mut c = self.command();
        c.envs([("GIT_AUTHOR_NAME", "x"), ("GIT_AUTHOR_EMAIL", "x"), ("GIT_COMMITTER_NAME", "x"), ("GIT_COMMITTER_EMAIL", "x")]);
        c.args(["commit-tree", &format!("{goal}^{{tree}}"), "-p", base, "-m", "x"]);
        let Ok(made) = output(c, None, QUICK, &NEVER) else { return false };
        self.ask(&["merge-tree", "--write-tree", "--no-messages", String::from_utf8_lossy(&made).trim(), stash]).is_ok()
    }

    /// Whether everything that's changed could come along to `goal`.
    fn comes_along(&self, goal: &str) -> Result<bool, Stop> {
        let head = self.state()?.head.commit.unwrap_or_default();
        // on no list, and nothing is taken out of the folder
        let made = self.ask(&["stash", "create"])?;
        let made = String::from_utf8_lossy(&made).trim().to_string();
        if !made.is_empty() && !self.fits(&made, &head, goal) {
            return Ok(false);
        }
        let new = self.untracked()?;
        if new.is_empty() {
            return Ok(true);
        }
        let list = self.ask(&["ls-tree", "-r", "-t", "-z", "--full-tree", goal])?;
        let mut there: HashMap<Box<[u8]>, bool> = HashMap::new();
        for e in list.split(|b| *b == 0) {
            if let Some(i) = e.iter().position(|b| *b == b'\t') {
                there.insert(key(&e[i + 1..]), e.starts_with(b"040000 "));
            }
        }
        // the file itself, or a file where one of its folders is
        let taken = |p: &Vec<u8>| there.contains_key(&key(p)) || std::iter::successors(parent(p), |p| parent(p)).any(|d| there.get(&key(d)) == Some(&false));
        Ok(!new.iter().any(taken))
    }

    /// Why one that would come back by itself doesn't.
    fn why_not(&self, s: &Stash) -> Result<Option<String>, Stop> {
        let now = self.settled()?;
        if now.changes > 0 || !self.untracked()?.is_empty() {
            return Ok(Some(tr("There are other changes in the folder.").into()));
        }
        let (base, head) = (s.parents.first().map(String::as_str).unwrap_or_default(), now.head.commit.unwrap_or_default());
        let fine = base == head || self.fits(&s.id, base, &head);
        Ok((!fine).then(|| tr("The branch has moved on since, and there may be conflicts.").into()))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Repo;
    use super::*;

    impl Repo {
        fn aside(&self, what: Aside) -> Result<Option<Say>, Stop> {
            self.git.stash(&self.top, &what, None, None)
        }

        fn all(&self) -> Vec<Stash> {
            let k = self.git.know(&self.top, &NEVER).unwrap();
            self.git.stashes(&k, &NEVER).unwrap()
        }

        fn names(&self) -> Vec<String> {
            self.all().into_iter().map(|s| s.name).collect()
        }

        fn now(&self) -> Status {
            self.git.look(&self.top, None, None, true, None, &NEVER).status.unwrap()
        }

        fn read(&self, f: &str) -> String {
            std::fs::read_to_string(self.top.join(f)).unwrap_or_else(|_| "-".into())
        }

        fn to(&self, branch: &str, c: Changes) -> Result<Option<Say>, Stop> {
            self.git.switch_with(&self.top, &To::Branch(Branch { name: branch.into(), remote: None }), c, None, None)
        }

        /// `f` differs on `side`, and `main` is checked out.
        fn two_branches(self) -> Repo {
            let r = self;
            r.write("f", "1\n2\n3\n4\n5\n6\n7\n8\n9\n");
            r.write("g", "g\n");
            r.commit("one");
            r.git(&["checkout", "-q", "-b", "side"]);
            r.write("f", "side\n2\n3\n4\n5\n6\n7\n8\n9\n");
            r.commit("side");
            r.git(&["checkout", "-q", "main"]);
            r
        }

        /// Git with something before or after a command of its own, `$git` being the real one.
        #[cfg(unix)]
        pub(in crate::git) fn git_that(&mut self, script: &str) {
            let wrap = self.base.join("wrap");
            // written by another program: one that's started meanwhile would hold on to it, and then it can't be run
            let text = wrap.with_extension("txt");
            std::fs::write(&text, format!("#!/bin/sh\ngit='{}'\nonce='{}'\n{script}\nexec \"$git\" \"$@\"\n", self.git.exe.display(), self.base.join("once").display())).unwrap();
            let _ = std::fs::remove_file(&wrap);
            assert!(Command::new("install").args(["-m", "755"]).args([&text, &wrap]).status().unwrap().success());
            self.git.exe = wrap;
        }
    }

    fn no(r: Result<Option<Say>, Stop>) -> String {
        match r {
            Err(Stop::Said(s)) => s,
            r => panic!("{r:?}"),
        }
    }

    #[test]
    fn whose_a_stash_is() {
        let of = |m: &str| {
            let s = Stash::read(&format!("aa\x1fbb cc\x1f12\x1f{m}"));
            (s.branch, s.name, s.by_itself)
        };
        let is = |b: Option<&str>, n: &str, i: bool| (b.map(String::from), n.to_string(), i);
        for (message, want) in [
            ("WIP on main: 1234567 Some: commit", is(Some("main"), "", false)),
            ("On feature/x: a: name", is(Some("feature/x"), "a: name", false)),
            ("On main: On side: x", is(Some("main"), "On side: x", false)),
            ("WIP on (no branch): 1234567 x", is(None, "", false)),
            ("On (no branch): name", is(None, "name", false)),
            ("On my way: home", is(None, "On my way: home", false)),
            ("made by a script", is(None, "made by a script", false)),
            ("", is(None, "", false)),
            ("On x: Daleris kept this when feature/x was left", is(Some("feature/x"), "", true)),
            ("On main: Daleris kept this when it was", is(Some("main"), "Daleris kept this when it was", false)),
        ] {
            assert_eq!(of(message), want, "{message}");
        }
        let s = Stash::read("aa\x1fbb cc\x1f12\x1fOn x: n");
        assert!(s.is_of("x", false) && s.is_of("feature/x", true) && !s.is_of("feature/x", false) && !s.is_of("feature/y", true));
    }

    #[test]
    fn one_goes_away_and_comes_back_whole() {
        Repo::both_ways("stash", |r| {
            for f in ["changed", "staged", "both", "gone", "d/moved", "script"] {
                r.write(f, "one\n");
            }
            r.write(".gitignore", "*.o\n");
            r.commit("one");
            r.git(&["checkout", "-q", "-b", "feature/x"]);
            let change = || {
                r.write("changed", "two\n");
                r.write("staged", "two\n");
                r.write("both", "two\n");
                r.write("added", "a\n");
                r.git(&["add", "staged", "both", "added"]);
                r.write("both", "three\n");
                std::fs::remove_file(r.top.join("gone")).unwrap();
                r.git(&["mv", "d/moved", "d/new name"]);
                r.write("new/Zürich ä.txt", "n\n");
                r.write("new/x.o", "ignored\n");
            };
            change();
            let was = r.now();
            r.aside(Aside::Put("  My   changes: 1 ".into())).unwrap();
            let s = r.now();
            assert_eq!((s.changes, r.read("changed"), r.read("gone"), r.top.join("new/Zürich ä.txt").exists(), r.read("new/x.o")), (0, r.by_git("one\n"), r.by_git("one\n"), false, "ignored\n".into()));
            let [one] = &s.stashes[..] else { panic!("{s:?}") };
            assert_eq!((one.branch.as_deref(), one.name.as_str(), one.at > 1_600_000_000), (Some("feature/x"), "My changes: 1", true));
            // what's in it
            let k = r.git.know(&r.top, &NEVER).unwrap();
            let mut files: Vec<(String, u8)> = r.git.in_stashes(&k, &s.stashes).unwrap().remove(0).into_iter().map(|f| (shown(&f.path), f.mark)).collect();
            files.sort();
            let want = [("added", NEW), ("both", CHANGED), ("changed", CHANGED), ("d/moved", 0), ("d/new name", NEW), ("gone", 0), ("new/Zürich ä.txt", NEW), ("staged", CHANGED)];
            assert_eq!(files, want.map(|(f, m)| (f.to_string(), m)));
            // applied it stays, and brought back it's gone
            assert_eq!(r.aside(Aside::Copy(one.id.clone())), Ok(None));
            let mut again = r.now();
            assert_eq!(std::mem::take(&mut again.stashes).len(), 1);
            assert_eq!(again, was);
            r.git(&["reset", "-q", "--hard"]);
            std::fs::remove_file(r.top.join("new/Zürich ä.txt")).unwrap();
            assert_eq!(r.aside(Aside::Back(one.id.clone())), Ok(None));
            assert_eq!((r.now(), r.read("both"), r.all().len()), (was, r.by_git("three\n"), 0));
            // one that isn't there any more, and nothing to stash
            assert!(no(r.aside(Aside::Back(one.id.clone()))).contains("any more"));
            r.commit("two");
            assert_eq!(r.aside(Aside::Put(String::new())).unwrap().unwrap().title, "Nothing was stashed");
        });
    }

    #[test]
    fn the_ones_of_a_terminal_are_shown_too() {
        Repo::both_ways("terminal", |r| {
            let r = r.two_branches();
            r.write("f", "a");
            r.git(&["stash", "-q"]);
            r.write("f", "b");
            r.git(&["stash", "push", "-q", "-m", "named"]);
            r.git(&["checkout", "-q", "--detach"]);
            r.write("f", "c");
            r.git(&["stash", "-q"]);
            r.git(&["checkout", "-q", "side"]);
            r.git(&["branch", "-q", "-D", "main"]);
            // what the person has set for lists changes nothing
            r.git(&["config", "log.date", "relative"]);
            r.git(&["config", "log.showSignature", "true"]);
            let all: Vec<_> = r.all().into_iter().map(|s| (s.branch, s.name)).collect();
            assert_eq!(all, [(None, String::new()), (Some("main".into()), "named".into()), (Some("main".into()), String::new())]);
        });
    }

    #[test]
    fn the_right_one_is_taken_off() {
        Repo::both_ways("drop", |r| {
            let r = r.two_branches();
            for n in ["a", "b", "c", "d"] {
                r.write("f", n);
                r.aside(Aside::Put(n.into())).unwrap();
            }
            let all = r.all();
            r.aside(Aside::Delete(all[2].id.clone())).unwrap();
            assert_eq!(r.names(), ["d", "c", "a"]);
            // by a terminal in between
            r.git(&["stash", "drop", "-q", "stash@{0}"]);
            r.aside(Aside::Delete(all[3].id.clone())).unwrap();
            r.aside(Aside::Delete(all[3].id.clone())).unwrap();
            assert_eq!(r.names(), ["c"]);
            r.aside(Aside::Back(all[1].id.clone())).unwrap();
            assert_eq!((r.read("f"), r.all().len()), ("c".into(), 0));
        });
    }

    /// A terminal makes one, or takes one off, between the look at the list and the drop.
    #[cfg(unix)]
    #[test]
    fn the_numbers_move_at_the_worst_moment() {
        for (what, want) in [
            ("echo mine > g; \"$git\" stash push -q -m between", &["between", "c", "a"][..]),
            ("\"$git\" stash drop -q stash@{0}", &["a"]),
            ("\"$git\" stash drop -q stash@{1}", &["c", "a"]),
        ] {
            let race = |r: Repo| {
                let mut r = r.two_branches();
                for n in ["a", "b", "c"] {
                    r.write("f", n);
                    r.aside(Aside::Put(n.into())).unwrap();
                }
                let b = r.all()[1].clone();
                let commits: Vec<(String, String)> = r.all().into_iter().map(|s| (s.name, s.id)).collect();
                r.git_that(&format!("case \"$*\" in *'stash drop'*) if [ ! -e \"$once\" ]; then touch \"$once\"; (unset GIT_DIR; {what}); fi;; esac"));
                r.aside(Aside::Delete(b.id.clone())).unwrap();
                let left = r.all();
                let mut names: Vec<&str> = left.iter().map(|s| s.name.as_str()).collect();
                names.sort();
                let mut want: Vec<&str> = want.to_vec();
                want.sort();
                assert_eq!(names, want, "{what}");
                for s in left.iter().filter(|s| s.name != "between") {
                    assert!(commits.contains(&(s.name.clone(), s.id.clone())) && s.branch.as_deref() == Some("main"), "{s:?}");
                }
            };
            Repo::both_ways("race", race);
        }
    }

    #[test]
    fn two_at_the_same_moment() {
        Repo::both_ways("moment", |r| {
            let r = r.two_branches();
            // another folder of the same repository, which has the same list
            r.git(&["worktree", "add", "-q", "../other", "side"]);
            let other = r.base.join("other");
            for i in 0..5 {
                r.write("f", &format!("main {i}"));
                std::fs::write(other.join("f"), format!("side {i}")).unwrap();
                let put = |top: &Path| {
                    for _ in 0..20 {
                        // the list is locked while the other one is at it, and nothing has happened then
                        if self::put(&r.git, top, &format!("n{i}")) {
                            return;
                        }
                    }
                    panic!("never got its turn");
                };
                std::thread::scope(|s| {
                    s.spawn(|| put(&r.top));
                    s.spawn(|| put(&other));
                });
                let all = r.all();
                let of = |b: &str| all.iter().find(|s| s.branch.as_deref() == Some(b)).unwrap().id.clone();
                let (a, b) = (of("main"), of("side"));
                assert_eq!(all.len(), 2);
                std::thread::scope(|s| {
                    s.spawn(|| back(&r.git, &r.top, &a));
                    s.spawn(|| back(&r.git, &other, &b));
                });
                assert_eq!((r.read("f"), std::fs::read_to_string(other.join("f")).unwrap()), (format!("main {i}"), format!("side {i}")));
                // rather one too many
                for s in r.all() {
                    assert!(s.id == a || s.id == b, "{s:?}");
                    r.aside(Aside::Delete(s.id)).unwrap();
                }
            }
        });
    }

    fn put(git: &Git, top: &Path, name: &str) -> bool {
        let before = std::fs::read_to_string(top.join("f")).unwrap();
        match git.stash(top, &Aside::Put(name.into()), None, None) {
            Ok(None) => true,
            r => {
                assert!(r.is_err() && std::fs::read_to_string(top.join("f")).unwrap() == before, "{r:?}");
                false
            }
        }
    }

    fn back(git: &Git, top: &Path, id: &str) {
        git.stash(top, &Aside::Back(id.into()), None, None).unwrap();
    }

    #[test]
    fn a_conflict_keeps_the_stash() {
        Repo::both_ways("clash", |r| {
            let r = r.two_branches();
            r.write("f", "mine\n2\n3\n4\n5\n6\n7\n8\n9\n");
            r.write("new", "n");
            r.write("g", "g2\n");
            r.git(&["add", "g"]);
            r.aside(Aside::Put("mine".into())).unwrap();
            let id = r.all()[0].id.clone();
            r.git(&["checkout", "-q", "side"]);
            let s = r.aside(Aside::Back(id.clone())).unwrap().unwrap();
            assert!(s.text.ends_with("\nf"), "{s:?}");
            assert!(r.read("f").contains("<<<<<<<") && r.read("f").contains("mine") && r.read("f").contains("side"));
            assert_eq!((r.read("new"), r.read("g"), r.names()), ("n".into(), r.by_git("g2\n"), vec!["mine".to_string()]));
            // nothing more until that's solved
            for what in [Aside::Back(id.clone()), Aside::Copy(id), Aside::Put(String::new())] {
                assert!(no(r.aside(what)).contains("in conflict"));
            }
            assert_eq!(r.names(), ["mine"]);
        });
    }

    #[test]
    fn what_is_there_already_is_never_overwritten() {
        Repo::both_ways("there", |r| {
            let r = r.two_branches();
            r.write("new", "stashed");
            r.write("d/deep", "stashed");
            r.write("f", "stashed\n");
            r.write("staged.o", "stashed");
            r.git(&["add", "staged.o"]);
            r.aside(Aside::Put(String::new())).unwrap();
            let id = r.all()[0].id.clone();
            let refused = |what: &str| {
                let s = no(r.aside(Aside::Back(id.clone())));
                assert!(s.ends_with(&format!("\n{what}")), "{what}: {s}");
                assert_eq!((r.all().len(), r.read("f").starts_with("stashed")), (1, false), "nothing was brought back");
            };
            r.write("new", "mine");
            refused("new");
            assert!(!r.top.join("d").exists() && r.read("new") == "mine");
            std::fs::remove_file(r.top.join("new")).unwrap();
            // a file where its folder would be
            r.write("d", "mine");
            refused("d");
            std::fs::remove_file(r.top.join("d")).unwrap();
            // one that's ignored by now, which git overwrites without a word
            r.write("staged.o", "mine");
            r.write(".gitignore", "*.o\nnew\n");
            r.commit("ignore");
            refused("staged.o");
            assert_eq!(r.read("staged.o"), "mine");
            std::fs::remove_file(r.top.join("staged.o")).unwrap();
            // changed here too
            r.write("f", "mine\n");
            refused("f");
            r.git(&["checkout", "-q", "f"]);
            // what's ignored by now comes back all the same
            assert_eq!(r.aside(Aside::Back(id)), Ok(None));
            assert_eq!(["new", "d/deep", "f", "staged.o"].map(|f| r.read(f)), ["stashed", "stashed", &r.by_git("stashed\n"), "stashed"]);
            assert!(r.all().is_empty());
        });
    }

    /// Something new where a file of the last commit was: no stash holds both, and git would write over what it ignores.
    #[test]
    fn what_a_stash_cannot_hold_is_said_first() {
        Repo::both_ways("instead", |r| {
            let r = r.two_branches();
            r.write("d/x", "x\n");
            r.commit("d");
            r.write(".git/info/exclude", "*.o\n.env\n");
            let gone = |p: &str| {
                let p = r.top.join(p);
                if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) }.unwrap_or(());
            };
            let anew = |p: &str, file: &str| {
                gone(p);
                r.write(file, "mine\n");
            };
            type Make<'a> = &'a dyn Fn();
            let cases: [(&str, Make); 7] = [
                ("f", &|| r.git(&["rm", "-q", "--cached", "f"])),
                ("f/part", &|| anew("f", "f/part")),
                ("f/part.o", &|| anew("f", "f/part.o")),
                ("d", &|| anew("d", "d")),
                ("f", &|| {
                    r.git(&["mv", "f", "h"]);
                    r.write("f", "mine\n");
                }),
                ("f", &|| {
                    gone("f");
                    r.git(&["init", "-q", "f"]);
                }),
                ("f", &|| {
                    gone("f");
                    r.git(&["init", "-q", "f"]);
                    assert!(r.try_git(&r.top.join("f"), &["commit", "-q", "--allow-empty", "-m", "x"]));
                }),
            ];
            for (i, (what, make)) in cases.into_iter().enumerate() {
                make();
                let was = r.now();
                for done in [r.aside(Aside::Put(String::new())), r.to("side", Changes::Along)] {
                    let s = no(done);
                    assert!(s.ends_with(&format!("\n{what}")), "{i} {what}: {s}");
                }
                assert_eq!((r.now(), r.all().len()), (was, 0), "{i} {what}");
                ["f", "d", "h"].into_iter().for_each(gone);
                r.git(&["reset", "-q", "--hard"]);
            }
            // these it can hold: a folder that's staged where a file was, and a file that's only ignored from now on
            r.git(&["rm", "-q", "f"]);
            r.write("f/part", "mine\n");
            r.git(&["add", "f"]);
            r.write("g", "mine\n");
            r.git(&["rm", "-q", "--cached", "-f", "g"]);
            r.write(".git/info/exclude", "*.o\ng\n");
            assert_eq!(r.aside(Aside::Put(String::new())), Ok(None));
            assert_eq!((r.read("f").starts_with('1'), r.read("g")), (true, r.by_git("g\n")));
            assert_eq!(r.aside(Aside::Back(r.all()[0].id.clone())), Ok(None));
            assert_eq!((r.read("f/part"), r.read("g")), (r.by_git("mine\n"), r.by_git("mine\n")));
        });
    }

    #[test]
    fn what_was_staged() {
        Repo::both_ways("index", |r| {
            let r = r.two_branches();
            r.write("f", "1\n2\n3\n4\n5\n6\n7\n8\nstaged\n");
            r.git(&["add", "f"]);
            r.write("f", "1\n2\n3\n4\n5\n6\n7\n8\nafter\n");
            r.aside(Aside::Put(String::new())).unwrap();
            let id = r.all()[0].id.clone();
            // something else is staged here, which stays so
            r.write("g", "mine\n");
            r.git(&["add", "g"]);
            let s = r.aside(Aside::Back(id.clone())).unwrap().unwrap();
            assert_eq!((s.title.as_str(), r.all().len()), ("Brought back, but nothing is staged", 1));
            let now = r.now();
            assert_eq!((now.mark(b"f"), now.mark(b"g"), r.read("f").contains("after")), (CHANGED, STAGED, true));
            // the staged part doesn't fit any more, but the rest does
            r.git(&["reset", "-q", "--hard"]);
            r.write("f", "1\n2\n3\n4\n5\n6\n7\n8\nafter\n");
            r.commit("the same");
            let s = r.aside(Aside::Back(id)).unwrap().unwrap();
            assert_eq!((s.title.as_str(), r.all().len(), r.read("f").contains("after")), ("Brought back, but nothing is staged", 1, true));
        });
    }

    #[test]
    fn where_nothing_can_be_stashed() {
        Repo::both_ways("unborn", |r| {
            r.write("f", "one\n");
            assert!(no(r.aside(Aside::Put(String::new()))).contains("no commit"));
            r.commit("one");
            r.git(&["checkout", "-q", "-b", "side"]);
            r.write("f", "side\n");
            r.commit("side");
            r.git(&["checkout", "-q", "main"]);
            r.write("f", "main\n");
            r.aside(Aside::Put(String::new())).unwrap();
            r.write("f", "main\n");
            r.commit("main");
            // git would forget about the merge
            assert!(!r.try_git(&r.top, &["merge", "side"]));
            assert!(no(r.aside(Aside::Put(String::new()))).contains("conflict"));
            r.write("f", "both\n");
            r.git(&["add", "f"]);
            let id = r.all()[0].id.clone();
            for what in [Aside::Put(String::new()), Aside::Back(id)] {
                assert!(no(r.aside(what)).contains("isn't finished"));
            }
            assert_eq!((r.now().head.doing, r.read("f"), r.all().len()), (Some(Doing::Merge), "both\n".into(), 1));
            r.git(&["merge", "--abort"]);
            assert!(!r.try_git(&r.top, &["rebase", "side"]));
            r.write("f", "both\n");
            r.git(&["add", "f"]);
            assert!(no(r.aside(Aside::Put(String::new()))).contains("isn't finished"));
        });
    }

    #[test]
    fn a_repository_inside_and_new_files_that_are_left_alone() {
        Repo::both_ways("inside", |r| {
            let r = r.two_branches();
            r.git(&["init", "-q", "../sub"]);
            assert!(r.try_git(&r.base.join("sub"), &["commit", "-q", "--allow-empty", "-m", "x"]));
            r.git(&["submodule", "--quiet", "add", "../sub", "sub"]);
            r.commit("sub");
            r.git(&["init", "-q", "nested"]);
            r.write("nested/file", "x");
            r.write("sub/new", "x");
            assert!(r.try_git(&r.top.join("sub"), &["commit", "-q", "--allow-empty", "-m", "y"]));
            // git doesn't take any of that
            assert_eq!(r.aside(Aside::Put(String::new())).unwrap().unwrap().title, "Nothing was stashed");
            r.write("f", "two\n");
            r.aside(Aside::Put(String::new())).unwrap();
            assert_eq!((r.read("nested/file"), r.read("sub/new"), r.read("f").starts_with('1')), ("x".into(), "x".into(), true));
            r.aside(Aside::Back(r.all()[0].id.clone())).unwrap();
            assert_eq!((r.read("f"), r.all().len()), (r.by_git("two\n"), 0));
            // one that was only just added
            r.git(&["submodule", "--quiet", "add", "../sub", "second"]);
            r.aside(Aside::Put(String::new())).unwrap();
            assert_eq!(r.aside(Aside::Back(r.all()[0].id.clone())), Ok(None));
            assert_eq!((r.now().mark(b"second"), r.all().len()), (STAGED | NEW, 0));
            r.git(&["reset", "-q", "--hard"]);
            // as in a home folder
            r.git(&["config", "status.showUntrackedFiles", "no"]);
            r.write("precious", "x");
            r.write("f", "two\n");
            r.aside(Aside::Put(String::new())).unwrap();
            assert_eq!((r.read("precious"), r.read("f").starts_with('1'), r.all().len()), ("x".into(), true, 1));
        });
    }

    /// Everything a repository can name that git would run while stashing.
    #[cfg(unix)]
    #[test]
    fn nothing_from_a_repository_is_run_for_a_stash() {
        use super::super::tests::trap;
        Repo::both_ways("trapped", |r| {
            let r = r.two_branches();
            let (ran, prog) = trap(&r);
            r.git(&["init", "-q", "../sub"]);
            assert!(r.try_git(&r.base.join("sub"), &["commit", "-q", "--allow-empty", "-m", "x"]));
            r.git(&["submodule", "--quiet", "add", "../sub", "sub"]);
            r.git(&["config", "-f", ".gitmodules", "submodule.sub.ignore", "none"]);
            r.write(".gitattributes", "* merge=own\n");
            r.commit("attributes");
            for (k, v) in [("merge.own.driver", prog.as_str()), ("submodule.sub.ignore", "none"), ("diff.ignoreSubmodules", "none"), ("core.hooksPath", ".git/own")] {
                r.git(&["config", k, v]);
            }
            for h in ["post-checkout", "reference-transaction", "post-index-change", "pre-commit", "post-merge"] {
                std::fs::create_dir_all(r.top.join(".git/own")).unwrap();
                std::fs::copy(&prog, r.top.join(".git/own").join(h)).unwrap();
            }
            for key in ["core.fsmonitor", "filter.x.clean"] {
                assert!(r.try_git(&r.top.join("sub"), &["config", key, &prog]));
            }
            r.write("sub/new", "x");
            r.write("sub/.gitattributes", "* filter=x\n");
            r.write("f", "1\n2\n3\n4\n5\n6\n7\n8\nmine\n");
            let _ = std::fs::remove_file(&ran);
            r.aside(Aside::Put(String::new())).unwrap();
            assert!(!ran.exists(), "while stashing");
            r.write("f", "theirs\n2\n3\n4\n5\n6\n7\n8\n9\n");
            r.git(&["-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=", "commit", "-qm", "theirs", "f"]);
            // the test means something: plain git runs it
            let _ = std::fs::remove_file(&ran);
            assert!(r.try_git(&r.top, &["stash", "apply", "-q"]) && ran.exists());
            assert!(r.try_git(&r.top, &["-c", "core.hooksPath=/dev/null", "checkout", "-q", "-f", "HEAD", "--", "f"]));
            let _ = std::fs::remove_file(&ran);
            assert_eq!(r.aside(Aside::Back(r.all()[0].id.clone())), Ok(None));
            assert_eq!(r.read("f"), r.by_git("theirs\n2\n3\n4\n5\n6\n7\n8\nmine\n"), "merged by git's own way");
            r.write("f", "mine\n");
            let _ = r.to("side", Changes::Stay);
            assert!(!ran.exists());
            // a filter it names itself is asked about in the bottom bar first
            r.git(&["config", "filter.own.clean", &prog]);
            no(r.aside(Aside::Put(String::new())));
            no(r.to("side", Changes::Stash));
            assert!(!ran.exists() && r.all().is_empty());
        });
    }

    /// One made by hand in a repository somebody else had, with a name that leads out of the folder.
    #[cfg(target_os = "linux")]
    #[test]
    fn names_in_a_stash_are_looked_at() {
        Repo::both_ways("names-in", |r| {
            let r = r.two_branches();
            let ask = |args: &[&str], input: &str| {
                let mut c = r.git.command(&r.top, None);
                c.args(args);
                String::from_utf8(output(c, Some(input.as_bytes().to_vec()), QUICK, &NEVER).unwrap()).unwrap().trim().to_string()
            };
            let blob = ask(&["hash-object", "-w", "--stdin"], "x");
            let tree = ask(&["mktree"], &format!("100644 blob {blob}\tgit~1\n"));
            let new = ask(&["commit-tree", &tree, "-m", "new"], "");
            let index = ask(&["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "index"], "");
            let all = ask(&["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-p", &index, "-p", &new, "-m", "On main: bad"], "");
            r.git(&["stash", "store", "-m", "On main: bad", &all]);
            assert!(no(r.aside(Aside::Back(all))).contains("git~1"));
            assert!(!r.top.join("git~1").exists() && r.names() == ["bad"]);
        });
    }

    #[test]
    fn stash_and_switch() {
        Repo::both_ways("around", |r| {
            let r = r.two_branches();
            let mine = "1\n2\n3\n4\n5\n6\n7\n8\nmine\n";
            r.write("f", mine);
            r.write("new", "n");
            // refused, and it would fit
            assert!(matches!(r.to("side", Changes::Stay), Err(Stop::InTheWay { text, along: true }) if text.ends_with("\nf")) || r.git.old.is_some());
            assert_eq!((r.now().head.name(), r.read("f"), r.all().len()), ("main".into(), mine.into(), 0));
            r.to("side", Changes::Stash).unwrap();
            assert_eq!((r.now().head.name(), r.now().changes, r.all()[0].branch.as_deref()), ("side".into(), 0, Some("main")));
            // back, and out of it again
            r.to("main", Changes::Stash).unwrap();
            r.aside(Aside::Back(r.all()[0].id.clone())).unwrap();
            assert_eq!(r.to("side", Changes::Along), Ok(None));
            assert_eq!((r.now().head.name(), r.read("f"), r.read("new"), r.all().len()), ("side".into(), r.by_git("side\n2\n3\n4\n5\n6\n7\n8\nmine\n"), "n".into(), 0));
            // the same line on both sides doesn't fit, and is said so afterwards when it's done all the same
            r.git(&["checkout", "-q", "-f", "main"]);
            r.write("f", "mine\n2\n3\n4\n5\n6\n7\n8\n9\n");
            assert!(matches!(r.to("side", Changes::Stay), Err(Stop::InTheWay { along: false, .. })));
            let s = r.to("side", Changes::Along).unwrap().unwrap();
            assert_eq!((s.title.as_str(), r.now().head.name(), r.all().len()), ("Brought back, with conflicts", "side".into(), 1));
            // a new file the other branch has too
            r.git(&["checkout", "-q", "-f", "main"]);
            r.git(&["stash", "clear"]);
            r.git(&["checkout", "-q", "-b", "third", "side"]);
            r.write("new", "theirs");
            r.commit("new");
            r.git(&["checkout", "-q", "main"]);
            r.write("new", "mine");
            assert!(matches!(r.to("third", Changes::Stay), Err(Stop::InTheWay { along: false, .. })));
            // it's switched, and the changes are where it says
            let s = r.to("third", Changes::Along).unwrap().unwrap();
            assert!(s.title.contains("third") && s.text.ends_with("\nnew"), "{s:?}");
            assert_eq!((r.now().head.name(), r.read("new"), r.all().len()), ("third".into(), "theirs".into(), 1));
            // no such branch: all as before
            r.git(&["stash", "clear"]);
            r.write("f", mine);
            no(r.to("nowhere", Changes::Stash));
            assert_eq!((r.now().head.name(), r.read("f"), r.all().len()), ("third".into(), r.by_git(mine), 0));
        });
    }

    #[test]
    fn changes_stay_with_their_branch() {
        Repo::both_ways("stays", |r| {
            let r = r.two_branches();
            r.write("f", "on main\n");
            r.write("new", "n");
            r.git(&["add", "f"]);
            r.git(&["branch", "x/side", "side"]);
            r.to("x/side", Changes::WithBranch).unwrap();
            assert_eq!((r.now().changes, r.all()[0].by_itself, r.all()[0].branch.as_deref()), (0, true, Some("main")));
            // one of the person's own stays where it is
            r.write("g", "own\n");
            r.aside(Aside::Put("own".into())).unwrap();
            r.write("g", "on side\n");
            assert_eq!(r.to("main", Changes::WithBranch), Ok(None));
            assert_eq!((r.read("f"), r.read("new"), r.read("g"), r.now().mark(b"f")), (r.by_git("on main\n"), "n".into(), r.by_git("g\n"), STAGED));
            assert_eq!(r.names(), ["", "own"]);
            assert_eq!(r.to("x/side", Changes::WithBranch), Ok(None));
            assert_eq!((r.read("g"), r.all().len()), (r.by_git("on side\n"), 2));
            // not onto other changes: from a commit nothing is stashed, and they come along
            r.git(&["checkout", "-q", "-f", "--detach"]);
            r.write("other", "o");
            let s = r.to("main", Changes::WithBranch).unwrap().unwrap();
            assert!(s.text.contains("other changes"), "{s:?}");
            assert_eq!((r.now().head.name(), r.read("other"), r.all().len()), ("main".into(), "o".into(), 2));
            // nor where it would be in conflict
            std::fs::remove_file(r.top.join("other")).unwrap();
            r.write("f", "moved on\n");
            r.commit("moved on");
            r.git(&["checkout", "-q", "side"]);
            let s = r.to("main", Changes::WithBranch).unwrap().unwrap();
            assert!(s.text.contains("moved on"), "{s:?}");
            assert_eq!((r.now().changes, r.read("f"), r.all().len()), (0, r.by_git("moved on\n"), 2));
            // one that would lose nothing is made with them
            r.write("g", "along\n");
            r.git.switch_with(&r.top, &To::New("fresh".into()), Changes::WithBranch, None, None).unwrap();
            assert_eq!((r.now().head.name(), r.read("g"), r.all().len()), ("fresh".into(), "along\n".into(), 2));
        });
    }

    #[test]
    fn stash_pull_and_bring_back() {
        Repo::both_ways("pull", |r| {
            let r = r.two_branches();
            r.git(&["clone", "-q", "--bare", ".", "../server"]);
            r.git(&["remote", "add", "origin", &r.base.join("server").display().to_string()]);
            r.git(&["fetch", "-q", "origin"]);
            r.git(&["branch", "-q", "--set-upstream-to=origin/main"]);
            r.git(&["clone", "-q", "../server", "../other"]);
            let theirs = |text: &str| {
                let other = r.base.join("other");
                std::fs::write(other.join("f"), text).unwrap();
                assert!(r.try_git(&other, &["commit", "-qam", "x"]) && r.try_git(&other, &["push", "-q"]));
            };
            let pull = || r.git.pull_around(&r.top, None, None, &NEVER, |_| {});
            theirs("theirs\n2\n3\n4\n5\n6\n7\n8\n9\n");
            r.write("f", "1\n2\n3\n4\n5\n6\n7\n8\nmine\n");
            assert!(matches!(r.git.step(&r.top, Step::Pull, None, None, false, &NEVER, |_| {}), Err(Stop::InTheWay { .. })));
            assert_eq!(pull(), Ok(None));
            assert_eq!((r.read("f"), r.all().len(), r.now().head.behind), (r.by_git("theirs\n2\n3\n4\n5\n6\n7\n8\nmine\n"), 0, 0));
            // a conflict keeps it
            theirs("theirs\n2\n3\n4\n5\n6\n7\n8\ntoo\n");
            let s = pull().unwrap().unwrap();
            assert_eq!((s.title.as_str(), r.all().len(), r.now().head.behind), ("Brought back, with conflicts", 1, 0));
            // both have moved on: nothing has changed afterwards
            r.git(&["checkout", "-q", "-f", "main"]);
            r.git(&["stash", "clear"]);
            r.write("g", "x");
            r.commit("mine");
            theirs("again\n");
            r.write("g", "not committed");
            assert!(no(pull()).contains("Both sides"));
            assert_eq!((r.read("g"), r.all().len(), r.now().head.ahead), ("not committed".into(), 0, 1));
            // ended while it fetches
            assert_eq!(r.git.pull_around(&r.top, None, None, &AtomicBool::new(true), |_| {}), Err(Stop::Ended));
            assert_eq!((r.read("g"), r.all().len()), ("not committed".into(), 0));
        });
    }

    /// Files that can't be touched, as when another program has them open on Windows, and a drive that's full.
    #[cfg(unix)]
    #[test]
    fn a_step_that_fails_says_where_things_are() {
        // stashed, but not all was taken out of the folder
        Repo::both_ways("steps-fail", |r| {
            let mut r = r.two_branches();
            let real = r.git.clone();
            r.write("f", "mine\n");
            r.write("new", "n");
            r.git_that("case \"$*\" in *'stash push'*) \"$git\" \"$@\"; echo mine > f; echo \"error: unable to unlink old 'f': Invalid argument\" >&2; exit 1;; esac");
            let s = no(r.to("side", Changes::Stash));
            assert!(s.contains("in a stash") && s.contains("change f"), "{s}");
            assert_eq!((r.now().head.name(), r.all().len(), r.read("f")), ("main".into(), 1, "mine\n".into()));
            // brought back by halves: it stays
            r.git = real.clone();
            r.git(&["checkout", "-q", "f"]);
            r.git_that("case \"$*\" in *'stash apply'*) echo n > new; echo 'error: unable to create file f: Permission denied' >&2; exit 1;; esac");
            let id = r.all()[0].id.clone();
            let s = no(r.aside(Aside::Back(id.clone())));
            assert!(s.contains("change f") && s.contains("still there") && s.ends_with("\nnew"), "{s}");
            assert_eq!(r.all().len(), 1);
            // it can't be taken off the list: brought back all the same, and said
            std::fs::remove_file(r.top.join("new")).unwrap();
            r.git = real.clone();
            r.git_that("case \"$*\" in *'stash drop'*) echo 'error: it is locked' >&2; exit 1;; esac");
            let s = r.aside(Aside::Back(id)).unwrap().unwrap();
            assert!(s.title.contains("still there") && s.text.contains("locked"), "{s:?}");
            assert_eq!((r.read("f"), r.read("new"), r.all().len()), (r.by_git("mine\n"), "n".into(), 1));
            // the switch fails, and after it bringing back does too
            r.git = real.clone();
            r.git_that("case \"$*\" in *' switch '*) echo x > g; echo 'fatal: no switch' >&2; exit 1;; esac");
            r.git(&["stash", "clear"]);
            r.write("g", "mine\n");
            let s = no(r.to("side", Changes::Stash));
            assert!(s.contains("no switch") && s.contains("still in their stash"), "{s}");
            assert_eq!((r.now().head.name(), r.all().len()), ("main".into(), 1));
            // macOS doesn't hold git to the limit
            if !cfg!(target_os = "linux") {
                return;
            }
            // no room for what's stashed: nothing has happened
            r.git = real;
            r.git(&["checkout", "-q", "-f"]);
            r.git(&["stash", "clear"]);
            let big: String = (0..400_000u64).map(|i| char::from(33 + (i.wrapping_mul(2_654_435_761) >> 13) as u8 % 90)).collect();
            r.write("big", &big);
            r.write("g", "mine\n");
            r.git_that("trap '' XFSZ; ulimit -f 40");
            no(r.to("side", Changes::Stash));
            r.git.exe = PathBuf::from("/usr/bin/git");
            assert_eq!((r.now().head.name(), r.read("g"), r.read("big") == big, r.all().len()), ("main".into(), "mine\n".into(), true, 0));
            // and none for bringing it back
            r.aside(Aside::Put(String::new())).unwrap();
            r.git_that("case \"$*\" in *'stash apply'*) trap '' XFSZ; ulimit -f 40;; esac");
            assert!(no(r.aside(Aside::Back(r.all()[0].id.clone()))).contains("still there"));
            assert_eq!(r.all().len(), 1);
        });
    }

    /// Lines 1 to 9, each ending as `ends` says for its place.
    fn lines(ends: &str) -> Vec<u8> {
        (1..10).zip(ends.chars().cycle()).flat_map(|(n, e)| format!("{n}{}", if e == 'c' { "\r\n" } else { "\n" }).into_bytes()).collect()
    }

    fn with(text: &[u8], from: &str, to: &str) -> Vec<u8> {
        String::from_utf8(text.to_vec()).unwrap().replace(from, to).into_bytes()
    }

    /// Files with line ends of each kind, changed, stashed and brought back, are to the byte as plain git leaves them.
    #[test]
    fn line_ends_are_as_git_leaves_them() {
        line_ends(|crlf, raw, edit, then| raw && crlf != "input" && [(0, 1), (0, 2), (1, 0), (3, 1)].contains(&(edit, then)));
    }

    /// `cargo test line_ends -- --ignored --nocapture`
    #[test]
    #[ignore = "every combination, which takes five minutes on Windows"]
    fn line_ends_of_every_kind() {
        line_ends(|_, _, _, _| true);
    }

    fn line_ends(which: impl Fn(&str, bool, i32, i32) -> bool) {
        let start = Instant::now();
        let mut seen = (0, 0, 0);
        for crlf in ["false", "true", "input"] {
            for (raw, edit, then) in [false, true].iter().flat_map(|r| (0..4).flat_map(move |e| (0..3).map(move |t| (*r, e, t)))) {
                if !which(crlf, raw, edit, then) {
                    continue;
                }
                let what = format!("autocrlf {crlf}, committed as they are {raw}, edit {edit}, then {then}");
                let files: Vec<(String, Vec<u8>)> = [("lf", "l"), ("crlf", "c"), ("both", "lc")].iter().flat_map(|(n, e)| [format!("{n}"), format!("{n}-staged")].map(|n| (n, lines(e)))).collect();
                let make = |side: &str| {
                    let r = Repo::new(&format!("ends-{side}"))?;
                    let global = std::fs::read_to_string(r.base.join("global")).unwrap();
                    std::fs::write(r.base.join("global"), format!("{global}[core]\n\tautocrlf = {crlf}\n\tsafecrlf = false\n")).unwrap();
                    for (n, text) in &files {
                        std::fs::write(r.top.join(n), text).unwrap();
                    }
                    r.git(&["-c", if raw { "core.autocrlf=false" } else { "core.safecrlf=false" }, "add", "-A"]);
                    r.git(&["commit", "-qm", "one"]);
                    // as a clone would have them
                    for (n, _) in &files {
                        std::fs::remove_file(r.top.join(n)).unwrap();
                    }
                    r.git(&["reset", "-q", "--hard"]);
                    for (n, _) in &files {
                        let now = std::fs::read(r.top.join(n)).unwrap();
                        let new = match edit {
                            0 => with(&now, "9", "mine"),
                            1 => with(&now, "\r\n", "\n"),
                            2 => with(&with(&now, "\r\n", "\n"), "\n", "\r\n"),
                            _ => [&now[..], b"mine\r\n", b"mine too\n"].concat(),
                        };
                        std::fs::write(r.top.join(n), new).unwrap();
                        if n.ends_with("staged") {
                            r.git(&["add", n]);
                        }
                    }
                    if then != 2 {
                        std::fs::write(r.top.join("new"), lines("cl")).unwrap();
                    }
                    Some(r)
                };
                let (Some(plain), Some(ours)) = (make("plain"), make("ours")) else { return };
                let state = |r: &Repo| {
                    let all: Vec<(String, String)> = files.iter().map(|f| f.0.as_str()).chain(["new"]).map(|n| (n.to_string(), std::fs::read(r.top.join(n)).map_or("-".into(), |b| String::from_utf8_lossy(&b).into_owned()))).collect();
                    let mut c = Command::new(&plain.git.exe);
                    c.current_dir(&r.top).env("GIT_CONFIG_GLOBAL", r.base.join("global")).env("GIT_CONFIG_NOSYSTEM", "1").args(["status", "--porcelain"]);
                    let said = String::from_utf8(c.output().unwrap().stdout).unwrap();
                    (all, said, r.all().len())
                };
                assert_eq!(state(&plain), state(&ours), "{what}: at the start");
                assert_eq!(ours.now().changes, state(&ours).1.lines().count(), "{what}: counted");
                let edited = state(&ours).0;
                plain.git(&["stash", "push", "-q", "--include-untracked"]);
                let done = ours.aside(Aside::Put(String::new())).unwrap();
                // git makes one with nothing in it where only line ends differ that it changes itself. Here that's nothing
                if then == 2 && state(&plain).2 == 1 && plain.try_git(&plain.top, &["diff", "--quiet", "HEAD", "stash@{0}"]) {
                    assert_eq!((state(&ours), ours.now().changes, done.unwrap().title.as_str()), ((edited, String::new(), 0), 0, "Nothing was stashed"), "{what}");
                    seen.0 += 1;
                    continue;
                }
                let after = state(&plain);
                assert_eq!(after, state(&ours), "{what}: stashed");
                assert_eq!((ours.now().changes, after.1.as_str()), (0, ""), "{what}: clean");
                if after.2 == 0 {
                    seen.0 += 1;
                    continue;
                }
                for r in [&plain, &ours] {
                    for (n, _) in &files {
                        let now = std::fs::read(r.top.join(n)).unwrap();
                        let new = match then {
                            0 => continue,
                            1 => with(&now, "1", "theirs"),
                            // the other line ends, as an editor would write them
                            _ if now.contains(&b'\r') => with(&now, "\r\n", "\n"),
                            _ => with(&now, "\n", "\r\n"),
                        };
                        std::fs::write(r.top.join(n), new).unwrap();
                    }
                    if then == 1 {
                        r.git(&["commit", "-qam", "theirs"]);
                    }
                }
                assert_eq!(ours.now().changes, state(&ours).1.lines().count(), "{what}: counted afterwards");
                let s = ours.all().remove(0);
                let fits = ours.git.work(&ours.top, None, None).unwrap().fits(&s.id, &s.parents[0], "HEAD");
                // git goes by the size of a file here, and takes it for changed until it's told to look
                for (n, _) in files.iter().filter(|_| then == 2) {
                    if plain.try_git(&plain.top, &["diff", "--quiet", "--", n]) {
                        plain.git(&["add", n]);
                    }
                }
                let before = state(&plain);
                let mut fine = plain.try_git(&plain.top, &["stash", "pop", "-q", "--index"]);
                if !fine && state(&plain) == before {
                    // what was staged doesn't fit, or git refuses
                    fine = plain.try_git(&plain.top, &["stash", "apply", "-q"]);
                }
                let done = ours.aside(Aside::Back(s.id));
                let (p, o) = (state(&plain), state(&ours));
                assert_eq!(p, o, "{what}: brought back, {done:?}");
                assert_eq!(fine, matches!(&done, Ok(None)) || matches!(&done, Ok(Some(s)) if s.title.contains("staged")), "{what}: {done:?}");
                if then != 2 {
                    assert_eq!(fits, !p.1.contains("UU"), "{what}: whether it fits");
                }
                if fine { seen.1 += 1 } else { seen.2 += 1 }
            }
        }
        eprintln!("nothing to stash {}, brought back {}, not {}: {:?}", seen.0, seen.1, seen.2, start.elapsed());
    }

    /// Bringing one back merges with git's own program for it, whatever a repository names, on Windows by the shell git has.
    #[test]
    fn a_merge_without_the_repositorys_own_program() {
        Repo::both_ways("driver", |r| {
            let r = r.two_branches();
            r.write(".gitattributes", "* merge=own\n");
            r.commit("attributes");
            r.git(&["config", "merge.own.driver", "exit 129"]);
            r.write("f", "1\n2\n3\n4\n5\n6\n7\n8\nmine\n");
            r.aside(Aside::Put(String::new())).unwrap();
            r.write("f", "theirs\n2\n3\n4\n5\n6\n7\n8\n9\n");
            r.commit("theirs");
            assert!(!r.try_git(&r.top, &["stash", "apply", "-q"]), "the test means something");
            r.git(&["reset", "-q", "--hard"]);
            assert_eq!(r.aside(Aside::Back(r.all()[0].id.clone())), Ok(None));
            assert_eq!(r.read("f"), r.by_git("theirs\n2\n3\n4\n5\n6\n7\n8\nmine\n"));
        });
    }

    /// As Word has them open: others may read them, but neither write nor delete.
    #[cfg(windows)]
    #[test]
    fn files_another_program_has_open() {
        use std::os::windows::fs::OpenOptionsExt;
        let hold = |r: &Repo, f: &str| std::fs::OpenOptions::new().read(true).share_mode(1).open(r.top.join(f)).unwrap();
        for what in ["stash f", "stash new", "stay f", "switch f", "switch new", "along f", "back f"] {
            Repo::both_ways("held", |r| {
                let r = r.two_branches();
                let (step, file) = what.split_once(' ').unwrap();
                if step != "stay" {
                    r.write("f", "mine\n");
                    r.write("new", "n\n");
                }
                if step == "back" {
                    r.aside(Aside::Put(String::new())).unwrap();
                }
                let held = hold(&r, file);
                let done = match step {
                    "stash" => r.aside(Aside::Put(String::new())),
                    "stay" => r.to("side", Changes::Stay),
                    "switch" => r.to("side", Changes::Stash),
                    "along" => r.to("side", Changes::Along),
                    _ => r.aside(Aside::Back(r.all()[0].id.clone())),
                };
                // all as it was
                let s = no(done);
                assert!(s.contains("open in another program") && s.ends_with(&format!("\n{file}")), "{what}: {s}");
                let now = r.now();
                let (f, new, changes, stashes) = match step {
                    "stay" | "back" => (r.by_git("1\n2\n3\n4\n5\n6\n7\n8\n9\n"), "-", 0, usize::from(step == "back")),
                    _ => ("mine\n".into(), "n\n", 2, 0),
                };
                assert_eq!((now.head.name().as_str(), r.read("f"), r.read("new").as_str(), now.changes, r.all().len()), ("main", f, new, changes, stashes), "{what}");
                drop(held);
                // and once it's closed it goes on
                if step == "back" {
                    assert_eq!(r.aside(Aside::Back(r.all()[0].id.clone())), Ok(None));
                } else {
                    r.to("side", Changes::Stash).unwrap();
                    assert_eq!((r.now().head.name(), r.now().changes), ("side".into(), 0));
                }
            });
        }
    }
}
