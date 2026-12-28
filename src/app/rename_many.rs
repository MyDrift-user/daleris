//! Renames many items in one go, with the new names shown before anything happens. One Ctrl+Z takes it all back.

use super::*;

/// What stands for a part of the item's own name, a number counting up and the day it was changed.
const OWN: &str = "{name}";
const NUMBER: &str = "{n}";
const DATE: &str = "{date}";

#[derive(Clone, PartialEq)]
struct Rules {
    /// what every name becomes, with the parts above in it. More n's, as in `{nnn}`, are a number with that many digits.
    name: String,
    find: String,
    with: String,
    regex: bool,
    /// as `CASES` has them
    case: usize,
    start: String,
    /// finding and the case are for the part after the last dot too
    endings: bool,
}

const CASES: [&str; 4] = [tx("As they are"), tx("lower case"), tx("UPPER CASE"), tx("First Letters")];

struct Item {
    path: PathBuf,
    name: String,
    is_dir: bool,
    mtime: u64,
}

pub(super) struct RenameMany {
    tab: u64,
    items: Vec<Item>,
    /// the other names in the folder, in lower case where the system doesn't tell them apart
    others: HashSet<String>,
    rules: Rules,
    /// what the names were last made with, and what came of it
    made: Option<(Rules, Result<Vec<String>, String>)>,
    /// by item: why it can't have that name
    wrong: HashMap<usize, String>,
    focus: bool,
}

/// How the system tells names apart.
fn alike(name: &str) -> String {
    if cfg!(target_os = "linux") { name.to_string() } else { name.to_lowercase() }
}

/// "photo.jpg" is "photo" and ".jpg"; a folder has no ending, nor has ".profile".
fn split(name: &str, is_dir: bool) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 && !is_dir => name.split_at(i),
        _ => (name, ""),
    }
}

fn in_case(s: &str, case: usize) -> String {
    match case {
        1 => s.to_lowercase(),
        2 => s.to_uppercase(),
        3 => {
            let mut start = true;
            let mut out = String::with_capacity(s.len());
            for c in s.chars() {
                if start { out.extend(c.to_uppercase()) } else { out.extend(c.to_lowercase()) }
                // an apostrophe doesn't start a word: "Anna's"
                start = !c.is_alphanumeric() && c != '\'' && c != '’';
            }
            out
        }
        _ => s.to_string(),
    }
}

/// The new name of each item, in their order, or what's wrong with the pattern to find.
fn new_names(r: &Rules, items: &[Item]) -> Result<Vec<String>, String> {
    let find = match r.regex && !r.find.is_empty() {
        true => Some(regex::Regex::new(&r.find).map_err(|e| e.to_string().lines().last().unwrap_or_default().trim_start_matches("error: ").to_string())?),
        false => None,
    };
    let change = |s: &str| {
        let s = match &find {
            Some(re) => re.replace_all(s, r.with.as_str()).into_owned(),
            None if r.find.is_empty() => s.to_string(),
            None => s.replace(&r.find, &r.with),
        };
        in_case(&s, r.case)
    };
    let start: u64 = r.start.trim().parse().unwrap_or(1);
    let day = |ft: u64| {
        let t = filetime_local(ft);
        format!("{:04}-{:02}-{:02}", t.year, t.month, t.day)
    };
    Ok(items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let (stem, ending) = if r.endings {
                let whole = change(&item.name);
                let (s, e) = split(&whole, item.is_dir);
                (s.to_string(), e.to_string())
            } else {
                let (s, e) = split(&item.name, item.is_dir);
                (change(s), e.to_string())
            };
            let mut out = String::new();
            let mut rest = r.name.as_str();
            while let Some(at) = rest.find('{') {
                out.push_str(&rest[..at]);
                rest = &rest[at..];
                let word = rest.find('}').map(|end| &rest[..=end]);
                let digits = word.map(|w| &w[1..w.len() - 1]).filter(|w| !w.is_empty() && w.bytes().all(|b| b == b'n')).map(str::len);
                match (word, digits) {
                    (Some(w), _) if w == OWN => out.push_str(&stem),
                    (Some(w), _) if w == DATE => out.push_str(&day(item.mtime)),
                    (_, Some(d)) => out.push_str(&format!("{:0d$}", start + i as u64)),
                    // a brace of the person's own
                    _ => {
                        out.push('{');
                        rest = &rest[1..];
                        continue;
                    }
                }
                rest = &rest[word.map_or(1, str::len)..];
            }
            out.push_str(rest);
            out + &ending
        })
        .collect())
}

/// Why an item can't have its new name, by its place.
fn problems(items: &[Item], names: &[String], others: &HashSet<String>) -> HashMap<usize, String> {
    let mut out = HashMap::new();
    let mut seen: HashMap<(Option<&Path>, String), usize> = HashMap::new();
    for (i, (item, name)) in items.iter().zip(names).enumerate() {
        let key = alike(name);
        let why = if name.trim().is_empty() || name == "." || name == ".." {
            Some(tr("Nothing is left of the name").to_string())
        } else if let Some(c) = name.chars().find(|c| if cfg!(windows) { c.is_control() || r#"\/:*?"<>|"#.contains(*c) } else { *c == '/' || *c == '\0' }) {
            Some(trf!("A name can't contain {character}", character = c))
        } else if cfg!(windows) && name.ends_with(['.', ' ']) {
            Some(tr("A name can't end with a dot or a space").to_string())
        } else if others.contains(&key) {
            Some(tr("Something else in the folder has this name").to_string())
        } else {
            None
        };
        if let Some(first) = seen.insert((item.path.parent(), key), i) {
            let same = tr("More than one would get this name");
            out.entry(first).or_insert_with(|| same.to_string());
            out.insert(i, same.to_string());
        } else if let Some(w) = why {
            out.insert(i, w);
        }
    }
    out
}

impl App {
    pub(super) fn ask_rename_many(&mut self, t: &Tab, paths: Vec<PathBuf>) {
        let id = t.id;
        let selected: HashSet<String> = paths.iter().map(|p| alike(&ops::file_name(p))).collect();
        let others = if t.searching() { HashSet::new() } else { t.entries.iter().map(|e| alike(&e.name)).filter(|n| !selected.contains(n)).collect() };
        let known: HashMap<&str, &Entry> = if t.searching() { HashMap::new() } else { t.entries.iter().map(|e| (&*e.name, e)).collect() };
        let items: Vec<Item> = paths
            .iter()
            .filter_map(|p| {
                let name = ops::file_name(p);
                known.get(name.as_str()).map(|e| Item { path: p.clone(), name, is_dir: e.is_dir, mtime: e.mtime })
            })
            .collect();
        let open = move |app: &mut App, items: Vec<Item>| {
            let rules = Rules { name: OWN.into(), find: String::new(), with: String::new(), regex: false, case: 0, start: "1".into(), endings: false };
            app.rename_many = Some(RenameMany { tab: id, items, others, rules, made: None, wrong: HashMap::new(), focus: true });
        };
        if items.len() == paths.len() {
            return open(self, items);
        }
        // what a search found isn't known well enough
        let look = move || paths.into_iter().filter_map(|p| fsx::stat(&p).map(|e| Item { name: ops::file_name(&p), path: p, is_dir: e.is_dir, mtime: e.mtime })).collect();
        self.aside("rename-many", look, open);
    }

    pub(super) fn rename_many_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.rename_many.take() else { return };
        if d.made.as_ref().is_none_or(|(r, _)| *r != d.rules) {
            let names = new_names(&d.rules, &d.items);
            d.wrong = names.as_ref().map(|n| problems(&d.items, n, &d.others)).unwrap_or_default();
            d.made = Some((d.rules.clone(), names));
        }
        let (mut go, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("rename_many")).frame(ops::dialog_frame(ctx)).show(ctx, |ui| {
            let width = (ctx.content_rect().width() - 100.0).clamp(480.0, 720.0);
            ui.set_width(width);
            ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0_f32, LINE());
            ui.label(egui::RichText::new(trf!("Rename {n} items", n = fmt_count(d.items.len()))).size(16.0).strong());
            ui.add_space(12.0);
            let label_w = [tr("New name"), tr("Find"), tr("Replace with"), tr("Upper and lower case"), tr("File endings too")].iter().map(|l| text_w(ui, l, 13.5)).fold(0.0, f32::max) + 16.0;
            let line = |ui: &mut Ui, label: &str, tip: &str, control: &mut dyn FnMut(&mut Ui)| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let (r, resp) = ui.allocate_exact_size(vec2(label_w - 8.0, by_look(30.0, 32.0)), Sense::hover());
                    ui.painter().text(r.left_center(), Align2::LEFT_CENTER, label, FontId::proportional(13.5), TEXT());
                    if !tip.is_empty() {
                        resp.on_hover_text(tip);
                    }
                    control(ui);
                });
                ui.add_space(4.0);
            };
            let field = |ui: &mut Ui, text: &mut String, width: f32, name: &str, bad: Option<&str>| {
                let mut edit = egui::TextEdit::singleline(text).desired_width(width - 8.0).min_size(vec2(0.0, 30.0)).align(egui::Align2::LEFT_CENTER);
                if bad.is_some() {
                    edit = edit.text_color(WARN());
                }
                let r = ui.add(edit);
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
                match bad {
                    Some(why) => r.on_hover_text(why),
                    None => r,
                }
            };
            let tip = format!("{OWN}  {}\n{NUMBER}  {}\n{DATE}  {}", tr("the name it has"), tr("a number, {nnn} with three digits"), tr("the day it was last changed"));
            line(ui, tr("New name"), &tip, &mut |ui| {
                let parts = [(tr("Name"), OWN), (tr("Number"), NUMBER), (tr("Date"), DATE)];
                let room: f32 = parts.iter().map(|(l, _)| text_w(ui, l, 13.5) + 8.0 * 3.0 + 2.0).sum();
                let r = field(ui, &mut d.rules.name, ui.available_width() - room, tr("New name"), None);
                if std::mem::take(&mut d.focus) {
                    r.request_focus();
                    // the cursor behind the name, where most people go on
                    let mut state = egui::TextEdit::load_state(ui.ctx(), r.id).unwrap_or_default();
                    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(d.rules.name.chars().count()))));
                    state.store(ui.ctx(), r.id);
                }
                for (label, part) in parts {
                    if settings_page::button(ui, None, label, true).on_hover_text(trf!("Puts {part} at the end", part = part)).clicked() {
                        d.rules.name.push_str(part);
                    }
                }
            });
            let bad = d.made.as_ref().and_then(|(_, n)| n.as_ref().err().cloned());
            line(ui, tr("Find"), "", &mut |ui| {
                field(ui, &mut d.rules.find, ui.available_width() - 40.0, tr("Find"), bad.as_deref());
                if toggle(ui, ".*", d.rules.regex, tr("Regular expression")) {
                    d.rules.regex = !d.rules.regex;
                }
            });
            line(ui, tr("Replace with"), "", &mut |ui| {
                field(ui, &mut d.rules.with, ui.available_width(), tr("Replace with"), None);
            });
            line(ui, tr("Upper and lower case"), "", &mut |ui| {
                let cases: Vec<(String, bool)> = CASES.iter().map(|c| (tr(c).to_string(), true)).collect();
                if let Some(i) = field_dropdown(ui, "rename-case", 160.0, tr(CASES[d.rules.case]), &cases, Some(d.rules.case), true).1 {
                    d.rules.case = i;
                }
                ui.add_space(12.0);
                ui.label(tr("Numbers from"));
                field(ui, &mut d.rules.start, 56.0, tr("Numbers from"), None);
            });
            line(ui, tr("File endings too"), tr("Find, replace and the case are also for what's after the last dot"), &mut |ui| {
                if settings_page::switch(ui, Some(d.rules.endings), tr("File endings too")).clicked() {
                    d.rules.endings = !d.rules.endings;
                }
            });
            ui.add_space(8.0);
            preview(ui, &d);
            ui.add_space(14.0);
            let changes = d.names().is_some_and(|n| n.iter().zip(&d.items).any(|(n, i)| *n != i.name));
            let ready = changes && d.wrong.is_empty();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                cancel = ui.add(secondary_button(tr("Cancel"))).clicked();
                go = ui.add_enabled(ready, primary_button(tr("Rename"), ready)).clicked() || (ready && ops::enter_says_yes(ui));
            });
        });
        if go {
            self.rename_all(d);
        } else if !cancel && !modal.should_close() {
            self.rename_many = Some(d);
        }
    }

    fn rename_all(&mut self, d: RenameMany) {
        let Some(names) = d.names() else { return };
        let pairs: Vec<(PathBuf, PathBuf)> = d.items.iter().zip(names).filter(|(i, n)| i.name != **n).map(|(i, n)| (i.path.clone(), i.path.with_file_name(n))).collect();
        let (id, asked, new) = (d.tab, pairs.len(), names.iter().cloned().collect::<HashSet<String>>());
        let Some(lane) = pairs.first().map(|p| p.0.clone()) else { return };
        self.away(&lane, "rename", move || crate::fileops::rename_many(&pairs), move |app, (steps, failed)| {
            app.with_tab(id, |_, t| t.renamed(&steps));
            if !steps.is_empty() {
                app.search_follows(Vec::new(), steps.clone());
                ops::note_renames(&steps);
                app.did(ops::Did::Rename(steps));
            }
            if let Some((p, e)) = failed.first() {
                let why = trf!("Couldn't rename \"{name}\": {error}", name = ops::file_name(p), error = e);
                app.toast(if failed.len() == 1 { why } else { trf!("{failed} of {count} items weren't renamed. {first}", failed = failed.len(), count = asked, first = why) }, true);
            }
            app.with_tab(id, |app, t| {
                if t.searching() {
                    return;
                }
                t.sel = new;
                app.start_load(t, true);
            });
        });
    }
}

impl RenameMany {
    fn names(&self) -> Option<&[String]> {
        self.made.as_ref().and_then(|(_, n)| n.as_ref().ok()).map(Vec::as_slice)
    }
}

/// A small button that stays down while it's on.
fn toggle(ui: &mut Ui, text: &str, on: bool, tip: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(32.0, 30.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, tip));
    if on || resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(R_BUTTON()), HOVER());
    }
    if on {
        ui.painter().rect_stroke(r, CornerRadius::same(R_BUTTON()), Stroke::new(1.0_f32, ACCENT()), StrokeKind::Inside);
    }
    ui.painter().text(r.center(), Align2::CENTER_CENTER, text, FontId::monospace(13.0), if on { TEXT() } else { DIM() });
    resp.on_hover_text(tip).clicked()
}

/// Every item with the name it has and the one it gets.
fn preview(ui: &mut Ui, d: &RenameMany) {
    const LINE_H: f32 = 24.0;
    let half = ui.available_width() / 2.0;
    let head = |ui: &Ui, x: f32, text: &str| ui.painter().text(pos2(x, ui.cursor().top() + 10.0), Align2::LEFT_CENTER, text, FontId::proportional(12.0), DIM());
    let left = ui.cursor().left();
    head(ui, left + 8.0, tr("Now"));
    head(ui, left + half + 8.0, tr("After"));
    ui.add_space(22.0);
    let height = (ui.ctx().content_rect().height() - 430.0).clamp(48.0, 288.0);
    egui::Frame::new().fill(BG()).stroke(Stroke::new(1.0_f32, LINE())).corner_radius(by_look(6, 12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical().max_height(height).min_scrolled_height(height).auto_shrink(false).show_rows(ui, LINE_H, d.items.len(), |ui, rows| {
            for i in rows {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), LINE_H), Sense::hover());
                let item = &d.items[i];
                let new = d.names().map_or(item.name.as_str(), |n| n[i].as_str());
                let wrong = d.wrong.get(&i);
                let font = FontId::proportional(13.0);
                let old = truncated(ui, &item.name, font.clone(), DIM(), half - 20.0);
                ui.painter().galley(pos2(r.left() + 8.0, r.center().y - old.size().y / 2.0), old, DIM());
                let colour = if wrong.is_some() { WARN() } else if new == item.name { DIM() } else { TEXT() };
                let after = truncated(ui, new, font, colour, half - 20.0);
                ui.painter().galley(pos2(r.left() + half + 8.0, r.center().y - after.size().y / 2.0), after, colour);
                if let Some(why) = wrong {
                    resp.on_hover_text(why);
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(names: &[&str]) -> Vec<Item> {
        names.iter().map(|n| Item { path: Path::new("d").join(n.trim_end_matches('/')), name: n.trim_end_matches('/').into(), is_dir: n.ends_with('/'), mtime: 133_000_000_000_000_000 }).collect()
    }
    fn rules(name: &str, find: &str, with: &str) -> Rules {
        Rules { name: name.into(), find: find.into(), with: with.into(), regex: false, case: 0, start: "9".into(), endings: false }
    }
    fn made(r: &Rules, names: &[&str]) -> Vec<String> {
        new_names(r, &items(names)).unwrap()
    }

    #[test]
    fn names_are_made_from_their_parts() {
        assert_eq!(made(&rules("trip {nnn}", "", ""), &["a.jpg", "b.JPG", "c.d/"]), ["trip 009.jpg", "trip 010.JPG", "trip 011"]);
        assert_eq!(made(&rules("{name}-{n}{x}{", "", ""), &["ü.tar.gz", ".profile"]), ["ü.tar-9{x}{.gz", ".profile-10{x}{"]);
        assert_eq!(made(&rules("{date}", "", ""), &["a.txt"])[0].len(), "2022-06-18.txt".len());
        assert_eq!(made(&rules("{name}", "img", "pic"), &["img_img.img"]), ["pic_pic.img"], "the ending is left alone");
        assert_eq!(made(&Rules { endings: true, case: 1, ..rules("{name}", "jpeg", "jpg") }, &["A.jpeg", "B.JPEG"]), ["a.jpg", "b.jpeg"]);
        assert_eq!(made(&Rules { regex: true, ..rules("{name}", r"(\d+)-(\d+)", "$2.$1") }, &["12-34.txt"]), ["34.12.txt"]);
        assert_eq!(made(&Rules { case: 3, ..rules("{name}", "", "") }, &["anna's BIG day.txt"]), ["Anna's Big Day.txt"]);
        assert!(new_names(&Rules { regex: true, ..rules("{name}", "(", "") }, &items(&["a"])).is_err());
    }

    #[test]
    fn names_that_cant_be_are_said_before() {
        let i = items(&["a.txt", "b.txt", "c.txt", "d"]);
        let others = HashSet::from(["taken.txt".to_string()]);
        let names = |n: [&str; 4]| n.map(String::from).to_vec();
        assert!(problems(&i, &names(["b.txt", "a.txt", "c.txt", "e"]), &others).is_empty(), "two that swap names are fine");
        let p = problems(&i, &names(["x", "x", "taken.txt", "a/b"]), &others);
        assert_eq!(p.len(), 4);
        assert_eq!(problems(&i, &names(["", "b", "c", "d"]), &others).len(), 1);
    }
}
