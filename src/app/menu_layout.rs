//! How the right-click menu is laid out: which item goes where, in which order, the dividers between them and the groups,
//! submenus of the person's own. `menu` draws the menu and its editor from the list made here.
//!
//! Dividers come by themselves where the kind of item changes, until the person moves, adds or takes away one. From then
//! on they're in the order like items, as `sep1`, `sep2` and so on, and `OWN` is the first of it.

use super::menu::{builtin_mode, find_entry, MEntry, MKind, G_ORG, G_TAIL};
use super::sidebar::apply_order;
use super::*;
use crate::policy::Policy;

/// An item and where it goes.
pub(super) type Placed = (MEntry, MenuMode);

/// "Show more options", which is in the menu like an item but always there.
pub(super) const MORE: &str = "app:moresub";
/// A divider and a group that are still to be made.
pub(super) const NEW_LINE: &str = "new:line";
pub(super) const NEW_GROUP: &str = "new:group";
/// In front of an order whose dividers are the person's own, so it still says so with none left. At the top it's never shown.
const OWN: &str = "sep0";

/// A submenu of the person's own.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct MenuGroup {
    pub key: String,
    pub name: String,
    /// keys of items and dividers, also of items other menus have
    pub items: Vec<String>,
}

/// Where something is put: into the menu, "Show more options" or "Not shown", or into a group.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Spot {
    Zone(MenuMode),
    Group(String),
}

/// A place in a menu: where, and before what, or at the end.
type Gap = (Spot, Option<String>);

/// A divider as the order has it.
fn is_sep(key: &str) -> bool {
    key.strip_prefix("sep").is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
}

/// The keys of an item and of everything in it.
fn all_keys<'a>(e: &'a MEntry, out: &mut HashSet<&'a str>) {
    out.extend(std::iter::once(e.key.as_str()).chain(e.alt_key.as_deref()));
    if let MKind::Sub(kids) = &e.kind {
        kids.iter().for_each(|k| all_keys(k, out));
    }
}

/// Any divider, also one that came by itself.
pub(super) fn is_line(key: &str) -> bool {
    is_sep(key) || key.starts_with("line:") || key == NEW_LINE
}

pub(super) fn is_group(key: &str) -> bool {
    key.starts_with("group:")
}

/// Can this go into a group? Not another group, nor what a menu has at its top level only.
pub(super) fn fits_in_group(key: &str) -> bool {
    !is_group(key) && ![NEW_GROUP, MORE, "app:quickrow"].contains(&key)
}

pub(super) fn divider(key: impl Into<String>) -> MEntry {
    MEntry { key: key.into(), label: tr("Divider").into(), glyph: None, tex: None, own: None, shortcut: String::new(), enabled: true, group: G_ORG, kind: MKind::Divider, alt_key: None }
}

/// Is there no line between items of these two kinds?
fn alike(a: u32, b: u32) -> bool {
    a == b || (a >= G_TAIL && b >= G_TAIL)
}

/// The first of `stem`1, `stem`2 and so on that isn't taken.
fn free(stem: &str, taken: impl Fn(&str) -> bool) -> String {
    (1u32..).map(|n| format!("{stem}{n}")).find(|k| !taken(k)).unwrap_or_default()
}

/// Gives each divider an administrator wrote a key of its own: they may all be called `sep`.
fn numbered(keys: Vec<String>, taken: &mut Vec<String>) -> Vec<String> {
    let named: Vec<String> = keys.iter().filter(|k| *k != "sep").cloned().collect();
    let mut out = Vec::with_capacity(keys.len());
    for mut k in keys {
        if is_sep(&k) && (k == "sep" || taken.contains(&k)) {
            k = free("sep", |k| taken.iter().chain(&named).any(|t| t == k));
        }
        taken.push(k.clone());
        out.push(k);
    }
    out
}

/// Keys on a line of the settings file. A key can be a name somebody gave, so it can hold what stands between them.
pub(super) fn write_keys(keys: &[String]) -> String {
    keys.iter().map(|k| k.replace('|', "%7C").replace('\t', "%09")).collect::<Vec<_>>().join("|")
}

pub(super) fn read_keys(text: &str) -> Vec<String> {
    text.split('|').filter(|k| !k.is_empty()).map(|k| k.replace("%7C", "|").replace("%09", "\t")).collect()
}

impl MenuGroup {
    /// The name comes last, as it can hold anything but a new line.
    pub(super) fn line(&self) -> String {
        format!("{}\t{}\t{}", self.key, write_keys(&self.items), self.name.replace(['\n', '\r'], " "))
    }

    pub(super) fn read(line: &str) -> Option<MenuGroup> {
        let mut parts = line.splitn(3, '\t');
        let (key, items, name) = (parts.next()?, parts.next()?, parts.next()?);
        (is_group(key) && !name.trim().is_empty()).then(|| MenuGroup { key: key.into(), name: name.into(), items: read_keys(items) })
    }
}

/// Which of these stay, when no divider may be first, last or right after another.
fn kept(lines: impl Iterator<Item = bool>) -> Vec<bool> {
    let mut keep = Vec::new();
    let (mut any, mut waits) = (false, None);
    for (i, line) in lines.enumerate() {
        keep.push(!line);
        if !line {
            if let Some(w) = waits.take() {
                keep[w] = true;
            }
            any = true;
        } else if any && waits.is_none() {
            waits = Some(i);
        }
    }
    keep
}

/// Without the dividers that would be first, last or right after another.
pub(super) fn tidy(v: Vec<MEntry>) -> Vec<MEntry> {
    let keep = kept(v.iter().map(|e| is_line(&e.key)));
    v.into_iter().zip(keep).filter(|(_, k)| *k).map(|(e, _)| e).collect()
}

/// The same for a whole list, where each zone has its own dividers and what isn't shown has none.
fn tidy_zones(v: Vec<Placed>) -> Vec<Placed> {
    let mut keep: Vec<bool> = v.iter().map(|(e, _)| !is_line(&e.key)).collect();
    for zone in [MenuMode::Show, MenuMode::More] {
        let at: Vec<usize> = (0..v.len()).filter(|&i| v[i].1 == zone).collect();
        for (i, k) in at.iter().zip(kept(at.iter().map(|&i| is_line(&v[i].0.key)))) {
            keep[*i] = k;
        }
    }
    v.into_iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| p).collect()
}

/// The dividers that come by themselves: where the kind of item changes.
fn usual_lines(v: Vec<Placed>) -> Vec<Placed> {
    let mut out: Vec<Placed> = Vec::with_capacity(v.len() + 4);
    let mut last: [Option<u32>; 2] = [None, None];
    for (e, m) in v {
        if m != MenuMode::Hide {
            let last = &mut last[(m == MenuMode::More) as usize];
            if last.is_some_and(|g| !alike(g, e.group)) {
                out.push((divider(format!("line:{}", e.key)), m));
            }
            *last = Some(e.group);
        }
        out.push((e, m));
    }
    out
}

/// Puts the items that are in a group into it, where the first of them was. `stays` for one that has to stay out.
fn gather(mut entries: Vec<MEntry>, groups: &[MenuGroup], stays: impl Fn(&MEntry) -> bool) -> Vec<MEntry> {
    for g in groups {
        let mut kids: Vec<MEntry> = Vec::new();
        let mut first: Option<(usize, u32)> = None;
        for key in &g.items {
            if is_sep(key) {
                kids.push(divider(key.as_str()));
                continue;
            }
            while let Some(i) = entries.iter().position(|e| (e.key == *key || e.alt_key.as_ref() == Some(key)) && fits_in_group(&e.key) && !stays(e)) {
                let e = entries.remove(i);
                if first.is_none_or(|(at, _)| i < at) {
                    first = Some((i, e.group));
                }
                kids.push(e);
            }
        }
        let (at, group) = first.unwrap_or_else(|| (entries.iter().position(|e| e.group > G_ORG).unwrap_or(entries.len()), G_ORG));
        let (tex, glyph) = kids.iter().find(|k| k.has_icon()).map_or((None, None), |k| (k.tex, k.glyph));
        entries.insert(at, MEntry { key: g.key.clone(), label: g.name.clone(), glyph, tex, own: None, shortcut: String::new(), enabled: true, group, kind: MKind::Sub(kids), alt_key: None });
    }
    entries
}

fn more_entry() -> MEntry {
    MEntry::sub(MORE, I_MORE, tr("Show more options"), G_TAIL, Vec::new())
}

/// "Show more options" goes first in the bottom block, above Properties, unless it was moved.
fn more_goes(v: &[Placed]) -> usize {
    v.iter().position(|(e, m)| *m == MenuMode::Show && !is_line(&e.key) && e.group >= G_TAIL).unwrap_or(v.len())
}

/// The menu while nobody has touched a divider.
fn usual(mut entries: Vec<MEntry>, order: &[String], mode: impl Fn(&MEntry) -> MenuMode) -> Vec<Placed> {
    let more_moved = order.iter().any(|k| k == MORE);
    if more_moved {
        let at = entries.iter().position(|e| e.group >= G_TAIL && mode(e) == MenuMode::Show).unwrap_or(entries.len());
        entries.insert(at, more_entry());
    }
    apply_order(&mut entries, order, |e| e.key.as_str());
    let mut out: Vec<Placed> = entries.into_iter().map(|e| (mode(&e), e)).map(|(m, e)| (e, m)).collect();
    // a group somebody put somewhere belongs to what's above it, so it brings no dividers along
    for i in 0..out.len() {
        if is_group(&out[i].0.key) && order.contains(&out[i].0.key) {
            let same = |p: &&Placed| p.1 == out[i].1;
            if let Some(g) = out[..i].iter().rev().find(same).or_else(|| out[i + 1..].iter().find(same)).map(|p| p.0.group) {
                out[i].0.group = g;
            }
        }
    }
    if !more_moved {
        out.insert(more_goes(&out), (more_entry(), MenuMode::Show));
    }
    usual_lines(out)
}

/// The menu with the person's own dividers. An item the order doesn't have goes beside its like, as it would without an
/// order, and one that has none here stands by itself between two dividers.
fn own(mut entries: Vec<MEntry>, order: &[String], mode: impl Fn(&MEntry) -> MenuMode) -> Vec<Placed> {
    let more_moved = order.iter().any(|k| k == MORE);
    if more_moved {
        entries.push(more_entry());
    }
    let mut out: Vec<Placed> = Vec::new();
    for k in order {
        let here: Vec<MEntry> = if is_sep(k) { vec![divider(k.as_str())] } else { entries.iter().filter(|e| e.key == *k).cloned().collect() };
        out.extend(here.into_iter().map(|e| (mode(&e), e)).map(|(m, e)| (e, m)));
    }
    for (i, e) in entries.iter().enumerate().filter(|(_, e)| !order.contains(&e.key)) {
        let m = mode(e);
        if m == MenuMode::Hide {
            out.push((e.clone(), m));
            continue;
        }
        let place = |out: &[Placed], n: &MEntry| out.iter().rposition(|(o, om)| o.key == n.key && *om == m && alike(o.group, e.group));
        if let Some(at) = entries[..i].iter().rev().find_map(|n| place(&out, n)) {
            out.insert(at + 1, (e.clone(), m));
        } else if let Some(at) = entries[i + 1..].iter().find_map(|n| place(&out, n)) {
            out.insert(at, (e.clone(), m));
        } else {
            let at = out.iter().position(|(o, om)| *om == m && !is_line(&o.key) && o.group > e.group).unwrap_or(out.len());
            let line = |side: &str| (divider(format!("line:{side}:{}", e.key)), m);
            out.splice(at..at, [line("above"), (e.clone(), m), line("below")]);
        }
    }
    if !more_moved {
        let at = more_goes(&out);
        let line = (at == out.len()).then(|| (divider(format!("line:{MORE}")), MenuMode::Show));
        out.splice(at..at, line.into_iter().chain([(more_entry(), MenuMode::Show)]));
    }
    tidy_zones(out)
}

/// Takes `key` out of `keys`, and with it the other dividers between its two neighbours: a menu that lacks what's between
/// them shows them as one. `stop` for the items seen in this menu, `line` for the dividers of the same zone.
fn take_line(keys: &mut Vec<String>, key: &str, stop: impl Fn(&str) -> bool, line: impl Fn(&str) -> bool) -> Vec<String> {
    let Some(at) = keys.iter().position(|k| k == key) else { return Vec::new() };
    let from = keys[..at].iter().rposition(|k| stop(k)).map_or(0, |p| p + 1);
    let to = keys[at..].iter().position(|k| stop(k)).map_or(keys.len(), |p| at + p);
    let gone: Vec<String> = keys[from..to].iter().filter(|k| *k != OWN && line(k)).cloned().collect();
    keys.retain(|k| !gone.contains(k));
    gone
}

impl Settings {
    /// Where an item goes. An administrator's fixed lists come first, then the person's own choice, then the
    /// administrator's defaults.
    pub(super) fn menu_mode(&self, e: &MEntry, pol: &Policy) -> MenuMode {
        if e.key == MORE {
            return MenuMode::Show;
        }
        if is_line(&e.key) {
            let more = pol.menu_place(&e.key, true) == Some("more") || self.line_in_more(&e.key) || pol.menu_place(&e.key, false) == Some("more");
            return if more { MenuMode::More } else { MenuMode::Show };
        }
        let keys = std::iter::once(e.key.as_str()).chain(e.alt_key.as_deref());
        let placed = |fixed: bool| {
            let places: Vec<&str> = keys.clone().filter_map(|k| pol.menu_place(k, fixed)).collect();
            if places.contains(&"hide") {
                Some(Some(MenuMode::Hide))
            } else if places.contains(&"more") {
                Some(Some(MenuMode::More))
            } else if places.contains(&"default") {
                Some(None)
            } else {
                None
            }
        };
        match placed(true) {
            Some(Some(mode)) => return mode,
            Some(None) => return builtin_mode(keys),
            None => {}
        }
        for k in keys.clone() {
            if let Some((m, _)) = self.menu_rules.get(k) {
                return *m;
            }
        }
        if let Some(Some(mode)) = placed(false) {
            return mode;
        }
        builtin_mode(keys)
    }

    fn line_in_more(&self, key: &str) -> bool {
        matches!(self.menu_rules.get(key), Some((MenuMode::More, _)))
    }

    /// The order the menu's items go in: an administrator's fixed order, the person's own, or the administrator's default.
    fn order_now(&self, pol: &Policy) -> Vec<String> {
        let given = |v: &str| numbered(policy::list(v), &mut Vec::new());
        if let Some(v) = pol.fixed_value(policy::MENU_ORDER) {
            return given(v);
        }
        if !self.menu_order.is_empty() {
            return self.menu_order.clone();
        }
        pol.recommended_value(policy::MENU_ORDER).map(given).unwrap_or_default()
    }

    /// The groups, from the same three.
    fn groups_now(&self, pol: &Policy) -> Vec<MenuGroup> {
        let given = |v: &str| {
            let mut taken = self.order_now(pol);
            let mut out: Vec<MenuGroup> = Vec::new();
            for (name, items) in policy::menu_groups(v) {
                let key = format!("group:{}", name.to_lowercase());
                if !out.iter().any(|g| g.key == key) {
                    out.push(MenuGroup { key, name, items: numbered(items, &mut taken) });
                }
            }
            out
        };
        if let Some(v) = pol.fixed_value(policy::MENU_GROUPS) {
            return given(v);
        }
        if let Some(own) = &self.menu_groups {
            return own.clone();
        }
        pol.recommended_value(policy::MENU_GROUPS).map(given).unwrap_or_default()
    }

    /// The menu's items in order, with the groups and the dividers, each with where it goes. A group nothing of which is
    /// in this menu is in the list too, for the editor.
    pub(super) fn arrange_menu(&self, entries: Vec<MEntry>, pol: &Policy) -> Vec<Placed> {
        let order = self.order_now(pol);
        // what an administrator's list puts into "Show more options" isn't in a group of the person's own
        let fixed_groups = pol.has_fixed(policy::MENU_GROUPS);
        let stays = |e: &MEntry| !fixed_groups && std::iter::once(&e.key).chain(&e.alt_key).any(|k| pol.menu_place(k, true) == Some("more"));
        let entries = gather(entries, &self.groups_now(pol), stays);
        let mode = |e: &MEntry| self.menu_mode(e, pol);
        if order.iter().any(|k| is_sep(k)) { own(entries, &order, mode) } else { usual(entries, &order, mode) }
    }

    /// What a submenu shows, with its dividers.
    pub(super) fn menu_kids(&self, e: &MEntry, pol: &Policy) -> Vec<MEntry> {
        let MKind::Sub(kids) = &e.kind else { return Vec::new() };
        let kids: Vec<MEntry> = kids.iter().filter(|k| is_line(&k.key) || (self.menu_mode(k, pol) != MenuMode::Hide && self.shows_something(k, pol))).cloned().collect();
        if is_group(&e.key) || e.key == MORE {
            return tidy(kids);
        }
        usual_lines(kids.into_iter().map(|k| (k, MenuMode::Show)).collect()).into_iter().map(|(k, _)| k).collect()
    }

    /// False for a submenu with nothing in it.
    fn shows_something(&self, e: &MEntry, pol: &Policy) -> bool {
        !matches!(e.kind, MKind::Sub(_)) || !self.menu_kids(e, pol).is_empty()
    }

    /// The menu as it opens: what's shown, with "Show more options" filled and "Customize this menu…" at the end of it.
    pub(super) fn finished_menu(&self, list: Vec<Placed>, pol: &Policy) -> Vec<MEntry> {
        let (mut main, mut more) = (Vec::new(), Vec::new());
        for (e, m) in list {
            match m {
                MenuMode::Show => main.push(e),
                MenuMode::More => more.push(e),
                MenuMode::Hide => {}
            }
        }
        if more.last().is_some_and(|e| e.group < G_TAIL) {
            more.push(divider("line:app:customize"));
        }
        more.push(MEntry::act("app:customize", I_SETTINGS, tr("Customize this menu…"), "", 999, Act::CustomizeMenu));
        if let Some(e) = main.iter_mut().find(|e| e.key == MORE) {
            e.kind = MKind::Sub(more);
        }
        main.retain(|e| self.shows_something(e, pol));
        tidy(main)
    }

    // ------------------------------------------------------------------ changing it

    pub(super) fn set_menu_mode(&mut self, e: &MEntry, mode: MenuMode, pol: &Policy) {
        for k in std::iter::once(&e.key).chain(&e.alt_key) {
            self.menu_rules.remove(k);
        }
        // only what's not so anyway
        if self.menu_mode(e, pol) != mode {
            self.menu_rules.insert(e.key.clone(), (mode, e.label.clone()));
        }
    }

    fn set_line_mode(&mut self, key: &str, more: bool) {
        self.menu_rules.remove(key);
        if more {
            self.menu_rules.insert(key.to_string(), (MenuMode::More, String::new()));
        }
    }

    /// The person's own groups, to change them: to begin with, those there are now.
    fn own_groups(&mut self, list: &[Placed], pol: &Policy) -> &mut Vec<MenuGroup> {
        if self.menu_groups.is_none() {
            let mut groups = self.groups_now(pol);
            // an administrator may know a Windows item by its label: from here on it goes by its key
            for (group, _) in list {
                let (Some(g), MKind::Sub(kids)) = (groups.iter_mut().find(|g| g.key == group.key), &group.kind) else { continue };
                for k in kids {
                    if let Some(i) = g.items.iter_mut().find(|i| Some(&**i) == k.alt_key.as_ref()) {
                        *i = k.key.clone();
                    }
                }
            }
            self.menu_groups = Some(groups);
        }
        self.menu_groups.get_or_insert_default()
    }

    /// Writes the order down as `list` has it, with the dividers if `lines`. What only other menus have stays after what it
    /// came after. Gives back the new keys of dividers that came by themselves.
    fn write_menu_order(&mut self, list: &[Placed], lines: bool, pol: &Policy) -> HashMap<String, String> {
        let old = self.order_now(pol);
        let inside: HashSet<String> = self.groups_now(pol).into_iter().flat_map(|g| g.items).collect();
        let mut names = HashMap::new();
        let mut keys: Vec<String> = Vec::new();
        for (e, m) in list {
            let mut key = e.key.clone();
            if is_line(&key) {
                if !lines {
                    continue;
                }
                if !is_sep(&key) {
                    key = free("sep", |k| old.iter().chain(&keys).any(|t| t == k) || inside.contains(k) || self.menu_rules.contains_key(k));
                    self.set_line_mode(&key, *m == MenuMode::More);
                    names.insert(e.key.clone(), key.clone());
                }
            }
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        for (i, k) in old.iter().enumerate() {
            if k == OWN || keys.contains(k) || inside.contains(k) {
                continue;
            }
            let at = old[..i].iter().rev().find_map(|p| keys.iter().position(|x| x == p)).map_or(0, |p| p + 1);
            keys.insert(at, k.clone());
        }
        if lines {
            keys.insert(0, OWN.into());
        }
        self.menu_order = keys;
        names
    }

    /// What's in a spot of this menu, in order, as the editor shows it.
    pub(super) fn in_spot(&self, list: &[Placed], spot: &Spot, pol: &Policy) -> Vec<MEntry> {
        match spot {
            Spot::Zone(zone) => list.iter().filter(|(_, m)| m == zone).map(|(e, _)| e.clone()).collect(),
            Spot::Group(key) => list.iter().find(|(e, _)| e.key == *key).map(|(e, _)| self.menu_kids(e, pol)).unwrap_or_default(),
        }
    }

    /// The group in this menu that `key` is in, whether it's shown there or not.
    fn group_with(list: &[Placed], key: &str) -> Option<String> {
        list.iter().filter(|(e, _)| is_group(&e.key)).find(|(e, _)| matches!(&e.kind, MKind::Sub(kids) if kids.iter().any(|k| k.key == key))).map(|(e, _)| e.key.clone())
    }

    /// Takes a divider out of the order or its group. `key` is its key in the order, `list` the menu before.
    fn take_menu_line(&mut self, list: &[Placed], key: &str, pol: &Policy) {
        let gone = if let Some(group) = Self::group_with(list, key) {
            let seen: Vec<String> = self.in_spot(list, &Spot::Group(group.clone()), pol).into_iter().map(|e| e.key).filter(|k| !is_line(k)).collect();
            let Some(g) = self.own_groups(list, pol).iter_mut().find(|g| g.key == group) else { return };
            take_line(&mut g.items, key, |k| seen.iter().any(|s| s == k), is_sep)
        } else {
            let more = self.line_in_more(key);
            let zone = if more { MenuMode::More } else { MenuMode::Show };
            let mut order = std::mem::take(&mut self.menu_order);
            let gone = take_line(&mut order, key, |k| !is_line(k) && list.iter().any(|(e, m)| e.key == k && *m == zone), |k| is_sep(k) && self.line_in_more(k) == more);
            self.menu_order = order;
            gone
        };
        for k in gone {
            self.menu_rules.remove(&k);
        }
    }

    /// Puts something somewhere, before `before` or at the end, or makes a new divider or group there. Gives back its key,
    /// or None if there's nothing to do.
    pub(super) fn put_in_menu(&mut self, list: &[Placed], key: &str, to: &Spot, before: Option<&str>, pol: &Policy) -> Option<String> {
        let hide = *to == Spot::Zone(MenuMode::Hide);
        let (line, new) = (is_line(key), key == NEW_LINE || key == NEW_GROUP);
        let in_group = matches!(to, Spot::Group(_));
        if (key == MORE && *to != Spot::Zone(MenuMode::Show)) || (in_group && !fits_in_group(key)) || (new && hide) {
            return None;
        }
        let top = list.iter().any(|(e, _)| e.key == key);
        let group = Self::group_with(list, key);
        let entry = find_entry(list, key);
        if !line && !new && !top && (hide || group.is_none()) {
            // it stays in its submenu, where it's shown or not
            self.set_menu_mode(&entry?, if hide { MenuMode::Hide } else { MenuMode::Show }, pol);
            return Some(key.into());
        }
        let there: Vec<String> = self.in_spot(list, to, pol).into_iter().map(|e| e.key).collect();
        if let Some(i) = there.iter().position(|k| k == key) {
            if there.get(i + 1).map(String::as_str) == before {
                return None;
            }
        }
        let owns = self.order_now(pol).iter().any(|k| is_sep(k));
        // a divider put where it wouldn't be seen, beside another one or at an end, is gone, not waiting there
        let seen = !line || {
            let mut gaps = Vec::new();
            self.gaps_in(list, key, to, owns, pol, &mut gaps, &mut None);
            gaps.iter().any(|(spot, b)| spot == to && b.as_deref() == before)
        };
        if new && !seen {
            return None;
        }
        let hide = hide || !seen;
        let lines = owns || (line && (top || !in_group));
        let mut names = self.write_menu_order(list, lines, pol);
        // without dividers of one's own, a place beside one is the place beside the next item
        let before = before.and_then(|b| there.iter().skip_while(|k| *k != b).find(|k| *k != key && (lines || in_group || !is_line(k))));
        let before = before.map(|b| names.get(b).unwrap_or(b).clone());
        let last = there.iter().rev().find(|k| *k != key && !is_line(k)).cloned();
        let mut key = names.remove(key).unwrap_or_else(|| key.to_string());

        if new {
            let groups = self.groups_now(pol);
            key = free(if line { "sep" } else { "group:" }, |k| {
                self.menu_order.iter().any(|t| t == k) || self.menu_rules.contains_key(k) || groups.iter().any(|g| g.key == k || g.items.iter().any(|t| t == k))
            });
            if !line {
                self.own_groups(list, pol).push(MenuGroup { key: key.clone(), name: tr("New group").into(), items: Vec::new() });
            }
        } else if line {
            self.take_menu_line(list, &key, pol);
            if hide {
                return None;
            }
        } else if group.is_some() {
            self.own_groups(list, pol).iter_mut().for_each(|g| g.items.retain(|k| *k != key));
        } else {
            self.menu_order.retain(|k| *k != key);
        }

        match to {
            Spot::Group(to) => {
                let g = self.own_groups(list, pol).iter_mut().find(|g| g.key == *to)?;
                let at = before.and_then(|b| g.items.iter().position(|k| *k == b)).unwrap_or(g.items.len());
                g.items.insert(at, key.clone());
                if line {
                    self.menu_rules.remove(&key);
                } else if let Some(e) = entry.filter(|e| self.menu_mode(e, pol) == MenuMode::Hide) {
                    self.set_menu_mode(&e, MenuMode::Show, pol);
                }
            }
            Spot::Zone(zone) => {
                let place = |k: String| self.menu_order.iter().position(|o| *o == k);
                let at = before.and_then(place).or_else(|| last.and_then(place).map(|p| p + 1)).unwrap_or(self.menu_order.len());
                self.menu_order.insert(at, key.clone());
                if line {
                    self.set_line_mode(&key, *zone == MenuMode::More);
                } else {
                    let e = entry.unwrap_or_else(|| MEntry::sub(&key, I_ADD, tr("New group"), G_ORG, Vec::new()));
                    self.set_menu_mode(&e, *zone, pol);
                }
            }
        }
        // two that are side by side in every menu are one
        let order = std::mem::take(&mut self.menu_order);
        for k in order {
            let double = is_sep(&k) && self.menu_order.last().is_some_and(|l| is_sep(l) && self.line_in_more(l) == self.line_in_more(&k));
            if double {
                self.menu_rules.remove(&k);
            } else {
                self.menu_order.push(k);
            }
        }
        Some(key)
    }

    /// Takes a divider away.
    pub(super) fn remove_menu_line(&mut self, list: &[Placed], key: &str, pol: &Policy) {
        let owns = self.order_now(pol).iter().any(|k| is_sep(k));
        let top = list.iter().any(|(e, _)| e.key == key);
        let names = self.write_menu_order(list, owns || top, pol);
        self.take_menu_line(list, names.get(key).map_or(key, String::as_str), pol);
    }

    /// Takes a group apart: what's in it goes where the group was.
    pub(super) fn take_group_apart(&mut self, list: &[Placed], key: &str, pol: &Policy) {
        let Some((group, mode)) = list.iter().find(|(e, _)| e.key == key) else { return };
        let owns = self.order_now(pol).iter().any(|k| is_sep(k));
        self.write_menu_order(list, owns, pol);
        let groups = self.own_groups(list, pol);
        let Some(i) = groups.iter().position(|g| g.key == key) else { return };
        let items = groups.remove(i).items;
        if let Some(at) = self.menu_order.iter().position(|k| k == key) {
            self.menu_order.splice(at..=at, items.iter().filter(|k| owns || !is_sep(k)).cloned());
        }
        for k in items.iter().filter(|k| owns && is_sep(k)) {
            self.set_line_mode(k, *mode == MenuMode::More);
        }
        if let MKind::Sub(kids) = &group.kind {
            for e in kids.iter().filter(|e| !is_line(&e.key)) {
                if self.menu_mode(e, pol) != MenuMode::Hide {
                    self.set_menu_mode(e, *mode, pol);
                }
            }
        }
        self.menu_rules.remove(key);
        self.menu_icons.remove(key);
        // the last one is gone: nothing to remember, unless an administrator's would come back
        if self.menu_groups.as_ref().is_some_and(Vec::is_empty) && pol.recommended_value(policy::MENU_GROUPS).is_none() {
            self.menu_groups = None;
        }
    }

    pub(super) fn rename_menu_group(&mut self, list: &[Placed], key: &str, name: &str, pol: &Policy) {
        if let Some(g) = self.own_groups(list, pol).iter_mut().find(|g| g.key == key) {
            g.name = name.to_string();
        }
    }

    /// Back to how it was before anybody changed something: the items of this menu, and the dividers and groups, which all
    /// menus share.
    pub(super) fn reset_menu(&mut self, list: &[Placed]) {
        let mut keys: HashSet<&String> = HashSet::new();
        for (e, _) in list {
            keys.extend(std::iter::once(&e.key).chain(&e.alt_key));
            if let (MKind::Sub(kids), true) = (&e.kind, is_group(&e.key)) {
                keys.extend(kids.iter().flat_map(|k| std::iter::once(&k.key).chain(&k.alt_key)));
            }
        }
        let goes = |k: &String| keys.contains(k) || is_sep(k) || is_group(k);
        self.menu_rules.retain(|k, _| !goes(k));
        self.menu_order.retain(|k| !goes(k));
        // the icon of a command of one's own belongs to the command
        let mut dressed = HashSet::new();
        list.iter().for_each(|(e, _)| all_keys(e, &mut dressed));
        self.menu_icons.retain(|k, _| !is_group(k) && (k.starts_with("custom:") || k.starts_with(ON_BAR) || !dressed.contains(k.as_str())));
        self.menu_groups = None;
    }

    /// Every place `key` could go to in a zone, from the top down, those in the groups included, and which of them it's at.
    pub(super) fn menu_gaps(&self, list: &[Placed], key: &str, zone: MenuMode, pol: &Policy) -> (Vec<Gap>, Option<usize>) {
        let owns = self.order_now(pol).iter().any(|k| is_sep(k));
        let (mut out, mut here) = (Vec::new(), None);
        self.gaps_in(list, key, &Spot::Zone(zone), owns, pol, &mut out, &mut here);
        (out, here)
    }

    #[allow(clippy::too_many_arguments)]
    fn gaps_in(&self, list: &[Placed], key: &str, spot: &Spot, owns: bool, pol: &Policy, out: &mut Vec<Gap>, here: &mut Option<usize>) {
        let all = self.in_spot(list, spot, pol);
        let mut passed = false;
        let mut prev: Option<&MEntry> = None;
        for i in 0..=all.len() {
            let next = all.get(i);
            if next.is_some_and(|e| e.key == key) {
                passed = true;
                continue;
            }
            let ok = if is_line(key) {
                // where it would be seen
                passed || [prev, next].iter().all(|e| e.is_some_and(|e| !is_line(&e.key)))
            } else {
                owns || matches!(spot, Spot::Group(_)) || !next.is_some_and(|e| is_line(&e.key))
            };
            if ok {
                if std::mem::take(&mut passed) {
                    *here = Some(out.len());
                }
                out.push((spot.clone(), next.map(|e| e.key.clone())));
            }
            if let Some(e) = next.filter(|e| is_group(&e.key) && fits_in_group(key) && *spot != Spot::Zone(MenuMode::Hide)) {
                self.gaps_in(list, key, &Spot::Group(e.key.clone()), owns, pol, out, here);
            }
            prev = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const G_OPEN: u32 = 10;
    const G_SHELL: u32 = 20;

    fn item(key: &str, group: u32) -> MEntry {
        MEntry::act(key, I_COPY, key, "", group, Act::Refresh)
    }

    /// A file's menu: opening it, two things to do with it, one an app adds, and Properties.
    fn file() -> Vec<MEntry> {
        vec![item("app:open", G_OPEN), item("app:contents", G_OPEN), item("app:zip", G_ORG), item("app:path", G_ORG), item("l:7-zip", G_SHELL), item("app:properties", G_TAIL + 1)]
    }

    fn folder() -> Vec<MEntry> {
        vec![item("app:open", G_OPEN), item("app:newtab", G_OPEN), item("app:zip", G_ORG), item("app:pin", G_ORG), item("app:path", G_ORG), item("app:properties", G_TAIL + 1)]
    }

    fn short(e: &MEntry) -> String {
        if is_line(&e.key) { "-".into() } else { e.key.trim_start_matches("app:").into() }
    }

    fn words(v: &[MEntry]) -> String {
        v.iter().map(short).collect::<Vec<_>>().join(" ")
    }

    fn menu(s: &Settings, entries: Vec<MEntry>, pol: &Policy) -> String {
        words(&s.finished_menu(s.arrange_menu(entries, pol), pol))
    }

    fn within(s: &Settings, entries: Vec<MEntry>, key: &str, pol: &Policy) -> String {
        let all = s.finished_menu(s.arrange_menu(entries, pol), pol);
        words(&s.menu_kids(all.iter().find(|e| e.key == key).expect("it's in the menu"), pol))
    }

    fn fresh() -> (Settings, Policy) {
        (Settings::defaults(), Policy::default())
    }

    /// As one does it in the editor: with the list as it is now.
    fn put(s: &mut Settings, entries: Vec<MEntry>, key: &str, to: Spot, before: Option<&str>) -> Option<String> {
        let pol = Policy::default();
        let list = s.arrange_menu(entries, &pol);
        s.put_in_menu(&list, key, &to, before, &pol)
    }

    fn shown() -> Spot {
        Spot::Zone(MenuMode::Show)
    }

    /// The menu as it was made before there were dividers and groups of one's own.
    fn as_before(s: &Settings, mut entries: Vec<MEntry>, order: &[String], pol: &Policy) -> (String, String) {
        apply_order(&mut entries, order, |e| e.key.as_str());
        let of = |mode| entries.iter().filter(|e| s.menu_mode(e, pol) == mode).cloned().collect::<Vec<_>>();
        let (mut main, mut more) = (of(MenuMode::Show), of(MenuMode::More));
        more.push(item("app:customize", 999));
        let at = main.iter().position(|e| e.group >= G_TAIL).unwrap_or(main.len());
        main.insert(at, item(MORE, G_TAIL));
        let drawn = |v: &[MEntry]| {
            let mut out: Vec<String> = Vec::new();
            let mut last: Option<u32> = None;
            for e in v {
                if last.is_some_and(|g| g != e.group) && !(last >= Some(G_TAIL) && e.group >= G_TAIL) {
                    out.push("-".into());
                }
                last = Some(e.group);
                out.push(short(e));
            }
            out.join(" ")
        };
        (drawn(&main), drawn(&more))
    }

    #[test]
    fn an_older_settings_file_gives_the_menu_it_gave() {
        let pol = Policy::default();
        let files = [
            "",
            "morder=app:path|app:zip|app:open|app:contents|l:7-zip|app:properties\n",
            "morder=app:properties|l:7-zip|app:open|app:gone\n",
            "morder=app:zip|app:open\nmenu=more\tapp:path\tCopy as path\nmenu=more\tapp:zip\tCompress to\n",
            "menu=hide\tapp:properties\tProperties\nmenu=more\tl:7-zip\t7-Zip\nmenu=hide\tapp:open\tOpen\n",
        ];
        for text in files {
            let s = Settings::load_from(Some(format!("version=3\n{text}")));
            for entries in [file(), folder()] {
                let was = as_before(&s, entries.clone(), &s.menu_order, &pol);
                assert_eq!((menu(&s, entries.clone(), &pol), within(&s, entries, MORE, &pol)), was, "{text}");
            }
        }
        assert_eq!(menu(&Settings::defaults(), file(), &pol), "open contents - zip path - l:7-zip - moresub properties");
    }

    #[test]
    fn a_divider_is_never_first_last_or_double() {
        let (mut s, pol) = fresh();
        s.menu_order = ["sep1", "sep2", "app:open", "sep3", "app:newtab", "sep4", "sep5", "app:zip", "app:path", "app:properties", "sep6", MORE, "sep7"].map(String::from).to_vec();
        assert_eq!(menu(&s, vec![item("app:open", G_OPEN), item("app:zip", G_ORG), item("app:path", G_ORG), item("app:properties", 91)], &pol), "open - zip path properties - moresub");
        // whatever a menu lacks
        for skip in 0..64u32 {
            let some: Vec<MEntry> = folder().into_iter().enumerate().filter(|(i, _)| skip & (1 << i) == 0).map(|(_, e)| e).collect();
            let m = menu(&s, some, &pol);
            assert!(!m.contains("- -") && !m.starts_with('-') && !m.ends_with('-'), "{m}");
        }
        // hidden items don't count, nor does a submenu with nothing in it
        for k in ["app:zip", "app:pin", "app:path"] {
            s.menu_rules.insert(k.into(), (MenuMode::Hide, k.into()));
        }
        assert_eq!(menu(&s, folder(), &pol), "open - newtab - properties - moresub");
    }

    #[test]
    fn the_first_divider_touched_makes_them_all_ones_own() {
        let (mut s, pol) = fresh();
        let line = s.arrange_menu(file(), &pol).iter().find(|(e, _)| is_line(&e.key)).unwrap().0.key.clone();
        let key = put(&mut s, file(), &line, shown(), Some("app:contents")).unwrap();
        assert_eq!(menu(&s, file(), &pol), "open - contents zip path - l:7-zip - moresub properties");
        // an item moved now brings none along
        put(&mut s, file(), "l:7-zip", shown(), Some("app:contents"));
        assert_eq!(menu(&s, file(), &pol), "open - l:7-zip contents zip path - moresub properties");
        // the others follow, and what they have more is beside its like
        assert_eq!(menu(&s, folder(), &pol), "open newtab - zip pin path - moresub properties");
        put(&mut s, file(), NEW_LINE, shown(), Some("app:path"));
        assert_eq!(menu(&s, file(), &pol), "open - l:7-zip contents zip - path - moresub properties");
        // beside another one it's one with it
        put(&mut s, file(), &key, shown(), Some("app:path"));
        assert_eq!(menu(&s, file(), &pol), "open l:7-zip contents zip - path - moresub properties");
        assert!(!s.menu_order.contains(&key));
        // and one put where there's nothing to divide isn't kept to turn up there later
        let was = s.menu_order.clone();
        assert_eq!(put(&mut s, file(), NEW_LINE, Spot::Zone(MenuMode::More), None), None);
        assert_eq!(put(&mut s, file(), NEW_LINE, shown(), None), None);
        assert_eq!(s.menu_order, was);
        let again = Settings::load_from(Some(format!("version=3\n{}", s.body())));
        assert_eq!(menu(&again, file(), &pol), menu(&s, file(), &pol));
    }

    #[test]
    fn with_every_divider_taken_away_none_comes_back_until_the_menu_is_reset() {
        let (mut s, pol) = fresh();
        for _ in 0..3 {
            let list = s.arrange_menu(file(), &pol);
            let line = list.iter().find(|(e, _)| is_line(&e.key)).expect("one is left").0.key.clone();
            s.remove_menu_line(&list, &line, &pol);
        }
        assert_eq!(menu(&s, file(), &pol), "open contents zip path l:7-zip moresub properties");
        let mut s = Settings::load_from(Some(format!("version=3\n{}", s.body())));
        assert_eq!(menu(&s, file(), &pol), "open contents zip path l:7-zip moresub properties");
        s.reset_menu(&s.arrange_menu(file(), &pol));
        assert!(s.menu_order.is_empty() && s.menu_rules.is_empty() && s.menu_groups.is_none());
        assert_eq!(menu(&s, file(), &pol), menu(&Settings::defaults(), file(), &pol));
    }

    #[test]
    fn a_divider_taken_away_leaves_none_that_was_hidden_behind_it() {
        let (mut s, pol) = fresh();
        s.menu_order = ["sep0", "app:open", "sep1", "app:contents", "sep2", "app:zip"].map(String::from).to_vec();
        assert!(menu(&s, folder(), &pol).starts_with("open newtab - zip"));
        let list = s.arrange_menu(folder(), &pol);
        s.remove_menu_line(&list, "sep1", &pol);
        assert!(menu(&s, folder(), &pol).starts_with("open newtab zip"), "{}", menu(&s, folder(), &pol));
    }

    #[test]
    fn a_new_item_goes_beside_its_like() {
        let (mut s, pol) = fresh();
        put(&mut s, folder(), NEW_LINE, shown(), Some("app:pin"));
        assert_eq!(menu(&s, folder(), &pol), "open newtab - zip - pin path - moresub properties");
        let mut more = folder();
        // two an app adds, where none was before, and one more to open it with
        more.splice(5..5, [item("l:7-zip", G_SHELL), item("l:git", G_SHELL)]);
        more.insert(2, item("app:terminal", G_OPEN));
        assert_eq!(menu(&s, more, &pol), "open newtab terminal - zip - pin path - l:7-zip l:git - moresub properties");
    }

    #[test]
    fn dividers_in_show_more_options_are_its_own() {
        let (mut s, pol) = fresh();
        let more = || Spot::Zone(MenuMode::More);
        for k in ["app:zip", "app:path"] {
            put(&mut s, file(), k, more(), None);
        }
        put(&mut s, file(), NEW_LINE, more(), Some("app:path"));
        assert_eq!(within(&s, file(), MORE, &pol), "zip - path - customize");
        assert_eq!(menu(&s, file(), &pol), "open contents - l:7-zip - moresub properties");
        let again = Settings::load_from(Some(format!("version=3\n{}", s.body())));
        assert_eq!(within(&again, file(), MORE, &pol), "zip - path - customize");
    }

    #[test]
    fn a_group_is_made_filled_ordered_and_taken_apart() {
        let (mut s, pol) = fresh();
        let g = put(&mut s, file(), NEW_GROUP, shown(), Some("app:zip")).unwrap();
        assert_eq!(menu(&s, file(), &pol), menu(&Settings::defaults(), file(), &pol), "an empty one isn't in the menu");
        assert!(s.arrange_menu(file(), &pol).iter().any(|(e, _)| e.key == g), "but in the editor");
        let to = || Spot::Group(g.clone());
        put(&mut s, file(), "app:zip", to(), None);
        put(&mut s, file(), "app:contents", to(), Some("app:zip"));
        put(&mut s, file(), "l:7-zip", to(), None);
        assert_eq!(menu(&s, file(), &pol), format!("open {g} - path - moresub properties"), "it belongs to what's above it");
        assert_eq!(within(&s, file(), &g, &pol), "contents zip l:7-zip");
        // a divider in a group leaves the others as they come
        put(&mut s, file(), NEW_LINE, to(), Some("l:7-zip"));
        assert_eq!(within(&s, file(), &g, &pol), "contents zip - l:7-zip");
        assert!(!s.menu_order.iter().any(|k| is_sep(k)));
        // with one item here it's a group all the same, and with none it's not there
        assert_eq!(within(&s, folder(), &g, &pol), "zip");
        assert!(!menu(&s, vec![item("app:open", G_OPEN), item("app:properties", 91)], &pol).contains("group"));
        // an item hidden inside comes back to its place, or is dragged out
        put(&mut s, file(), "app:zip", Spot::Zone(MenuMode::Hide), None);
        assert_eq!(within(&s, file(), &g, &pol), "contents - l:7-zip");
        put(&mut s, file(), "app:zip", shown(), Some("app:path"));
        assert!(menu(&s, file(), &pol).contains("zip path"), "{}", menu(&s, file(), &pol));
        assert_eq!(put(&mut s, file(), &g, to(), None), None, "no group in itself");
        // into "Show more options" as a whole, and back out of the group
        put(&mut s, file(), &g, Spot::Zone(MenuMode::More), None);
        assert_eq!(within(&s, file(), MORE, &pol), format!("{g} - customize"));
        s.take_group_apart(&s.arrange_menu(file(), &pol), &g, &pol);
        assert_eq!(within(&s, file(), MORE, &pol), "contents - l:7-zip - customize");
        assert!(s.menu_groups.is_none() && !s.body().contains("group:"));
    }

    #[test]
    fn a_group_has_the_icon_of_its_first_item_with_one() {
        let (mut s, pol) = fresh();
        s.menu_groups = Some(vec![MenuGroup { key: "group:1".into(), name: "Rotate".into(), items: vec!["app:open".into(), "app:zip".into()] }]);
        let mut entries = file();
        entries[0].glyph = None;
        entries[2].glyph = Some(I_ZIP);
        let list = s.arrange_menu(entries, &pol);
        let g = &list.iter().find(|(e, _)| e.key == "group:1").unwrap().0;
        assert_eq!((g.glyph, g.label.as_str()), (Some(I_ZIP), "Rotate"));
    }

    #[test]
    fn groups_survive_the_settings_file_whatever_their_name() {
        let mut s = Settings::defaults();
        let names = ["Rotate", "a|b", "tab\there", "x=y", "50%7C off", " \"quoted\" ", "Größe ändern"];
        let group = |(i, name): (usize, &&str)| MenuGroup { key: format!("group:{i}"), name: name.to_string(), items: vec!["custom:a|b\tc=d".into(), "sep1".into(), "v:rotate90".into()] };
        s.menu_groups = Some(names.iter().enumerate().map(group).collect());
        s.menu_order = vec!["group:3".into(), "custom:a|b".into(), "app:zip".into()];
        let again = Settings::load_from(Some(format!("version=3\n{}", s.body())));
        assert_eq!(again.menu_groups, s.menu_groups);
        assert_eq!(again.menu_order, s.menu_order);
        // broken lines are no groups, and none at all is remembered as that
        let odd = Settings::load_from(Some("version=3\nmgroup=nonsense\nmgroup=app:zip\ta\tb\nmgroup=group:1\tapp:zip\t \n".into()));
        assert_eq!(odd.menu_groups, Some(Vec::new()));
        assert!(odd.body().contains("mgroup=\n"));
        assert_eq!(Settings::load_from(Some("version=3\n".into())).menu_groups, None);
    }

    #[test]
    fn a_change_in_one_menu_leaves_the_order_of_the_others() {
        let (mut s, pol) = fresh();
        put(&mut s, file(), "app:contents", shown(), Some("app:open"));
        assert!(menu(&s, file(), &pol).starts_with("contents open - "));
        put(&mut s, folder(), "app:path", shown(), Some("app:zip"));
        assert_eq!(menu(&s, file(), &pol), "contents open - path zip - l:7-zip - moresub properties");
    }

    #[test]
    fn the_keyboard_goes_through_every_place() {
        let (mut s, pol) = fresh();
        let g = put(&mut s, folder(), NEW_GROUP, shown(), Some("app:pin")).unwrap();
        put(&mut s, folder(), "app:path", Spot::Group(g.clone()), None);
        let walk = |s: &Settings, key: &str| {
            let (gaps, here) = s.menu_gaps(&s.arrange_menu(folder(), &pol), key, MenuMode::Show, &pol);
            (gaps.into_iter().map(|(spot, b)| format!("{}{}", if matches!(spot, Spot::Group(_)) { ">" } else { "" }, b.unwrap_or_default().trim_start_matches("app:"))).collect::<Vec<_>>().join(" "), here)
        };
        // into the group and out again, never to one side of a divider that comes by itself
        assert_eq!(walk(&s, "app:zip"), (format!("open newtab {g} >path > pin moresub properties "), Some(2)));
        assert_eq!(walk(&s, "app:path"), (format!("open newtab zip {g} > pin moresub properties "), Some(4)));
        assert_eq!(walk(&s, &g).0, "open newtab zip pin moresub properties ", "not into itself");
        // a new divider only where it would be seen
        assert_eq!(walk(&s, NEW_LINE).0, format!("newtab {g} pin properties"));
    }

    #[test]
    fn an_administrators_order_carries_dividers_and_groups() {
        let mut s = Settings::defaults();
        let fixed = |v: Vec<(&'static str, &str)>| Policy { fixed: v.into_iter().map(|(k, v)| (k, v.to_string())).collect(), ..Default::default() };
        let pol = fixed(vec![(policy::MENU_ORDER, "app:zip | sep | group:tools | sep | app:open"), (policy::MENU_GROUPS, "Tools>l:7-zip>sep>app:path | Empty>v:nothing")]);
        assert!(pol.menu_locked());
        s.menu_order = vec!["app:open".into(), "app:zip".into()];
        s.menu_groups = Some(vec![MenuGroup { key: "group:1".into(), name: "Mine".into(), items: vec!["app:zip".into()] }]);
        assert_eq!(menu(&s, file(), &pol), "zip - group:tools - open contents - moresub properties", "the person's own wait");
        assert_eq!(within(&s, file(), "group:tools", &pol), "l:7-zip - path");
        // none at all: one at the top, which isn't shown
        assert_eq!(menu(&Settings::defaults(), file(), &fixed(vec![(policy::MENU_ORDER, "sep|app:open|app:zip|l:7-zip|app:properties")])), "open contents zip path l:7-zip moresub properties");
        // an order without any has the usual ones
        assert_eq!(menu(&Settings::defaults(), file(), &fixed(vec![(policy::MENU_ORDER, "app:path|app:zip")])), "open contents - path zip - l:7-zip - moresub properties");
        // what a fixed list hides or moves is hidden and moved in the person's groups too
        let pol = fixed(vec![(policy::MENU_HIDDEN, "app:zip")]);
        assert!(!menu(&s, file(), &pol).contains("group") && !menu(&s, file(), &pol).contains("zip path"));
        let pol = fixed(vec![(policy::MENU_MORE, "app:zip")]);
        assert_eq!(within(&s, file(), MORE, &pol), "zip - customize");
        // a default holds until the person changes something, from what's there
        let pol = Policy { recommended: vec![(policy::MENU_GROUPS, "Tools>app:zip>app:path".into())], ..Default::default() };
        let mut s = Settings::defaults();
        assert_eq!(within(&s, file(), "group:tools", &pol), "zip path");
        let list = s.arrange_menu(file(), &pol);
        s.put_in_menu(&list, "app:zip", &shown(), Some("app:open"), &pol);
        assert_eq!(within(&s, file(), "group:tools", &pol), "path");
        s.take_group_apart(&s.arrange_menu(file(), &pol), "group:tools", &pol);
        assert!(!menu(&s, file(), &pol).contains("group"), "and one taken apart stays so");
        s.reset_menu(&s.arrange_menu(file(), &pol));
        assert_eq!(within(&s, file(), "group:tools", &pol), "zip path");
    }
}
