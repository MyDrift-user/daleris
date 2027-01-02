//! The introduction: on the first start, and from Settings > General. The words are at the left, and beside them is the
//! app itself, smaller than it is: it gets a part of the window as if that was all of it, and does what the step is about
//! in a folder of samples. What's in it can't be clicked.

use super::*;
use crate::download::{Now, State, Want};

/// The picture among the samples, which most of it is shown with, and the folder Git knows.
pub(super) const PHOTO: &str = "beach.png";
const PROJECT: &str = "project"; // i18n-ignore: a folder's name
/// The one that's dragged to the sidebar.
pub(super) const FOLDER: &str = "invoices"; // i18n-ignore: a folder's name

#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    Welcome,
    Look,
    /// on Windows, where another program opens folders until somebody says otherwise
    Folders,
    Tabs,
    Search,
    Preview,
    Activity,
    Downloads,
    Places,
    Git,
    Own,
}

const STEPS: [Step; 11] = [Step::Welcome, Step::Look, Step::Folders, Step::Tabs, Step::Search, Step::Preview, Step::Activity, Step::Downloads, Step::Places, Step::Git, Step::Own];

/// What the window does by itself during a step.
#[derive(Clone, Copy)]
enum Do {
    Nothing,
    Choose,
    Tab,
    Panes,
    Type,
    Large,
    Run,
    Panel,
    Downloads,
    Settings,
    Take,
    Pin,
    Branch,
}

/// When something happens in a step, in seconds, and what's lit and pointed at by then, by its name in `spot`.
type Beat = (f32, &'static str, Do);

fn beats(step: Step) -> &'static [Beat] {
    match step {
        Step::Welcome | Step::Folders => &[],
        Step::Look => &[(0.0, "", Do::Choose)],
        Step::Tabs => &[(1.3, "newtab", Do::Tab), (3.2, "list", Do::Panes)],
        Step::Search => &[(1.1, "search", Do::Type), (2.9, "list", Do::Nothing)],
        Step::Preview => &[(1.1, "photo", Do::Choose), (2.1, "preview", Do::Nothing), (4.0, "photo", Do::Large)],
        Step::Activity => &[(0.0, "activity", Do::Run), (1.5, "activity", Do::Panel)],
        Step::Downloads => &[(1.1, "downloads", Do::Downloads), (1.9, "list", Do::Nothing)],
        Step::Places => &[(1.1, "folder", Do::Take), (2.1, "sidebar", Do::Pin)],
        Step::Git => &[(0.9, "list", Do::Nothing), (2.2, "git", Do::Branch)],
        Step::Own => &[(1.1, "settings", Do::Settings), (1.9, "list", Do::Nothing)],
    }
}

/// The app's own size in there. It's drawn as large as there's room for.
const APP: egui::Vec2 = vec2(920.0, 580.0);

/// On its way from one place to another.
#[derive(Clone, Copy)]
struct Glide {
    from: egui::Pos2,
    to: egui::Pos2,
    since: f64,
}

impl Glide {
    const TAKES: f64 = 0.55;

    fn at(&self, now: f64) -> egui::Pos2 {
        let x = if crate::motion::still() { 1.0 } else { ((now - self.since) / Self::TAKES).clamp(0.0, 1.0) as f32 };
        self.from.lerp(self.to, x * x * (3.0 - 2.0 * x))
    }

    fn go(&mut self, to: egui::Pos2, now: f64) {
        if self.to != to {
            *self = Glide { from: self.at(now), to, since: now };
        }
    }
}

/// Where everything is, in the points the app has in there.
#[derive(Clone, Copy)]
struct Place {
    /// how many of them one of the window's own points is
    k: f32,
    window: Rect,
    words: Rect,
    foot: Rect,
    app: Rect,
}

impl Place {
    /// In a window of that size, in its own points. `grown` is how far the app is on its way to all of it, from 0 to 1.
    fn new(size: egui::Vec2, grown: f32) -> Place {
        let edge = (size.x * 0.03).clamp(20.0, 44.0);
        let top = chrome::title_h() + 10.0;
        let foot = Rect::from_min_max(pos2(edge, size.y - 60.0), pos2(size.x - edge, size.y - 16.0));
        let words = ((size.x - 2.0 * edge) * 0.3).clamp(220.0, 340.0);
        let (wide, high) = (size.x - 3.0 * edge - words, foot.top() - 6.0 - top);
        // hardly larger than it is, and with the words beside it in the middle
        let s = (wide / APP.x).min(high / APP.y).clamp(0.1, 1.25);
        let left = (size.x - words - edge - APP.x * s) / 2.0;
        let app = Rect::from_min_size(pos2(left + words + edge, top + (high - APP.y * s) / 2.0), APP * s);
        let head = app.top();
        let (app, s) = (app.lerp_towards(&Rect::from_min_size(egui::Pos2::ZERO, size), grown), egui::lerp(s..=1.0, grown));
        let all = |r: Rect| Rect::from_min_max((r.min.to_vec2() / s).to_pos2(), (r.max.to_vec2() / s).to_pos2());
        Place { k: 1.0 / s, window: all(Rect::from_min_size(egui::Pos2::ZERO, size)), words: all(Rect::from_min_max(pos2(left, head), pos2(left + words, foot.top() - 6.0))), foot: all(foot), app: all(app) }
    }
}

pub(super) struct Intro {
    step: Step,
    /// when it began, once the window was made ready for it, and how many of its beats are over
    since: Option<f64>,
    beat: usize,
    /// the settings as they were, for going back to them. None on the first start, where there are none yet
    before: Option<(String, Palette)>,
    chosen: Option<Preset>,
    /// the samples, and the tabs that are only there for this: the first one shows them
    samples: Option<PathBuf>,
    tabs: Vec<u64>,
    /// the tab that was in front, which comes back
    back: u64,
    /// made-up jobs for the activity button, since when
    running: Option<f64>,
    pointer: Option<Glide>,
    place: Option<Place>,
    keys: Vec<Key>,
    /// the folder is on its way with the pointer
    carries: bool,
    /// the downloads there really are, while others are shown
    downloads: Option<Vec<(Want, Now)>>,
    /// it's over, and the app grows to all of the window: since when, and how far it is
    leaves: Option<(f64, f32)>,
    /// a press got through, and so does its release
    held: bool,
}

/// Where something is that a step can be about, from where it's drawn.
pub(super) fn spot(ctx: &egui::Context, name: &'static str, r: Rect) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(("intro-spot", name)), (r, pass)));
}

fn find(ctx: &egui::Context, name: &'static str) -> Option<Rect> {
    let (r, pass) = ctx.data(|d| d.get_temp::<(Rect, u64)>(egui::Id::unique(("intro-spot", name))))?;
    (ctx.cumulative_pass_nr() - pass <= 2 && r.is_positive()).then_some(r)
}

impl Intro {
    /// How round the app's corners are in there.
    fn corner(&self) -> u8 {
        (10.0 * (1.0 - self.leaves.map_or(0.0, |l| l.1))).round() as u8
    }

    /// Whether that tab is only there for this.
    pub(super) fn has(&self, id: u64) -> bool {
        self.tabs.contains(&id)
    }

    /// What the activity button shows meanwhile, done up to where it would be by now.
    pub(super) fn jobs(&self, ctx: &egui::Context) -> Option<[f32; 2]> {
        let t = (ctx.input(|i| i.time) - self.running?) as f32;
        ctx.request_repaint();
        Some(if crate::motion::still() { [0.7, 0.4] } else { [(0.15 + t / 14.0).min(0.97), (0.05 + t / 24.0).min(0.9)] })
    }

    /// Before a frame: gives the app its part of the window, and keeps the mouse and the keyboard out of it.
    pub(super) fn frame_it(&mut self, raw: &mut egui::RawInput) {
        // all of it comes in the window's own points
        let own = raw.viewport().native_pixels_per_point.unwrap_or(1.0);
        if let Some(r) = raw.screen_rect {
            self.place = Some(Place::new(r.size(), self.leaves.map_or(0.0, |l| l.1)));
        }
        let Some(place) = self.place else { return };
        raw.screen_rect = Some(place.app);
        raw.viewports.entry(raw.viewport_id).or_default().native_pixels_per_point = Some(own / place.k);
        let may = |p: egui::Pos2| !place.app.contains(p) && self.leaves.is_none();
        raw.dropped_files.clear();
        raw.hovered_files.clear();
        for e in std::mem::take(&mut raw.events) {
            match e {
                egui::Event::PointerMoved(p) => {
                    let p = (p.to_vec2() * place.k).to_pos2();
                    raw.events.push(if may(p) || self.held { egui::Event::PointerMoved(p) } else { egui::Event::PointerGone });
                }
                egui::Event::PointerButton { pos, button, pressed, modifiers } => {
                    let pos = (pos.to_vec2() * place.k).to_pos2();
                    if may(pos) || (!pressed && self.held) {
                        self.held = pressed;
                        raw.events.push(egui::Event::PointerButton { pos, button, pressed, modifiers });
                    } else if pressed {
                        // a click on the app plays it again
                        (self.since, self.beat) = (None, 0);
                    }
                }
                egui::Event::Key { key, pressed: true, .. } => self.keys.push(key),
                egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Copy | egui::Event::Cut | egui::Event::Ime(_) | egui::Event::MouseWheel { .. } | egui::Event::Zoom(_) | egui::Event::Touch { .. } => {}
                other => raw.events.push(other),
            }
        }
    }
}

impl App {
    /// `first`: nothing was ever set here.
    fn open_intro(&mut self, first: bool) {
        if self.intro.is_some() {
            return;
        }
        let before = (!first).then(|| (self.settings.text(&self.tab_list()), pal()));
        self.set_panes(false, None);
        let back = self.tabs[self.active].id;
        self.intro = Some(Intro { step: Step::Welcome, since: None, beat: 0, before, chosen: first.then_some(Preset::Enhanced), samples: None, tabs: Vec::new(), back, running: None, pointer: None, place: None, keys: Vec::new(), carries: false, downloads: None, leaves: None, held: false });
        let git = self.settings.git;
        self.aside("intro-samples", move || samples(git), |app, made| match (made, app.intro.is_some()) {
            (Ok(dir), true) => {
                let id = app.push_tab(Loc::Dir(dir.clone()));
                app.active = app.tabs.len() - 1;
                if let Some(i) = &mut app.intro {
                    (i.samples, i.tabs) = (Some(dir), vec![id]);
                }
            }
            (Ok(dir), false) => forget(dir),
            (Err(e), _) => log::warn!("no samples for the introduction: {e}"),
        });
    }

    /// Between two frames, when every tab is in its place: opens it on a first start, or when Settings asked for it.
    pub(super) fn intro_wanted(&mut self, now: f64) {
        /// So long the app takes to fill the window, in seconds.
        const GROWS: f64 = 0.5;
        if let Some((since, part)) = self.intro.as_mut().and_then(|i| i.leaves.as_mut()) {
            let x = ((now - *since) / GROWS) as f32;
            if x >= 1.0 || crate::motion::still() {
                self.intro = None;
                return;
            }
            // off at once, and gently there
            *part = 1.0 - (1.0 - x.max(0.0)).powi(3);
        }
        if std::mem::take(&mut self.intro_asked) {
            return self.open_intro(false);
        }
        // not in a window that's kept out of sight, and not in pictures for tests
        let ours = self.picker.is_none() && !waits_for_win_e() && (self.shot.is_none() || test_real_settings());
        if self.intro.is_none() && !self.settings.intro_seen && ours {
            // one that was closed in the middle of it has settings by now, which stay
            let fresh = std::mem::take(&mut self.settings.fresh);
            if fresh {
                self.settings.first_preset();
                self.refilter_tabs();
                self.apply_theme();
            }
            if self.settings.intro {
                self.open_intro(fresh);
            } else {
                self.settings.intro_seen = true;
            }
        }
    }

    /// At the start of a frame: has the app do what the step shows.
    pub(super) fn intro_drive(&mut self, ctx: &egui::Context) {
        let Some(mut i) = self.intro.take_if(|i| i.leaves.is_none()) else { return };
        let now = ctx.input(|i| i.time);
        if i.since.is_none() && (i.step == Step::Welcome || i.samples.is_some()) {
            self.intro_ready(&mut i);
            (i.since, i.beat) = (Some(now), 0);
        }
        if let (Some(since), Some(&(at, _, what))) = (i.since, beats(i.step).get(i.beat)) {
            let t = (now - since) as f32;
            // what isn't there yet, such as a folder that's still being read, is waited for
            if (crate::motion::still() || t >= at) && (self.intro_do(ctx, &mut i, what, t - at) || t > at + 3.0) {
                i.beat += 1;
            }
            ctx.request_repaint();
        }
        if i.step == Step::Downloads {
            i.downloads = Some(std::mem::replace(&mut self.downloads.all, downloads(i.running.map_or(0.0, |r| (now - r) as f32))));
        }
        self.intro = Some(i);
    }

    /// The window as every step begins: one tab with the samples, and nothing open over it.
    fn intro_ready(&mut self, i: &mut Intro) {
        self.quick_look = None;
        if self.activity.open {
            self.toggle_activity();
        }
        (i.running, i.carries) = (None, false);
        egui::Popup::close_all(&self.ctx);
        self.set_panes(false, None);
        if let Some(dir) = &i.samples {
            self.settings.sections.iter_mut().for_each(|s| s.pins.retain(|p| !p.starts_with(dir)));
        }
        for id in i.tabs.split_off(i.tabs.len().min(1)) {
            self.drop_tab(id);
        }
        let (Some(dir), Some(&id)) = (&i.samples, i.tabs.first()) else { return };
        let loc = Loc::Dir(if i.step == Step::Git { dir.join(PROJECT) } else { dir.clone() });
        self.active = self.tabs.iter().position(|t| t.id == id).unwrap_or(0);
        self.with_tab(id, |app, t| {
            if !t.query.is_empty() {
                t.query.clear();
                app.query_changed(t);
            }
            t.sel.clear();
            t.cursor = None;
            app.update_sel_info(t);
            if t.loc != loc {
                app.navigate(t, loc);
            }
        });
    }

    fn drop_tab(&mut self, id: u64) {
        if let Some(n) = self.tabs.iter().position(|t| t.id == id).filter(|_| self.tabs.len() > 1) {
            let gone = self.tabs.remove(n);
            self.search_closed(&gone);
            if self.active > n || self.active >= self.tabs.len() {
                self.active = self.active.saturating_sub(1);
            }
        }
    }

    /// `t` is for how long it's been at it. Whether that's done.
    fn intro_do(&mut self, ctx: &egui::Context, i: &mut Intro, what: Do, t: f32) -> bool {
        let Some(&id) = i.tabs.first() else { return true };
        let samples = i.samples.clone().unwrap_or_default();
        let mut done = true;
        let mut page = |app: &mut App, loc: Loc| {
            i.tabs.push(app.push_tab(loc));
            app.active = app.tabs.len() - 1;
        };
        match what {
            Do::Nothing => {}
            Do::Tab => page(self, Loc::Dir(samples.join("Pictures"))), // i18n-ignore: a folder's name
            Do::Downloads => {
                page(self, Loc::Downloads);
                i.running = Some(ctx.input(|i| i.time));
            }
            Do::Take => i.carries = true,
            Do::Pin => {
                i.carries = false;
                if let Some(s) = self.settings.section_mut("quick").filter(|_| !policy::current().sidebar_locked() && !policy::is_fixed("spin")) {
                    s.pins.push(samples.join(FOLDER));
                }
            }
            Do::Branch => {
                ctx.data_mut(|d| d.insert_temp(branch_id(), true));
            }
            Do::Settings => {
                self.settings_page = settings_page::Page::ContextMenu;
                page(self, Loc::Settings);
            }
            Do::Panes => {
                // the tab just opened goes beside it
                i.tabs.split_off(1).into_iter().for_each(|id| self.drop_tab(id));
                self.active = self.tabs.iter().position(|t| t.id == id).unwrap_or(0);
                self.set_panes(true, Some(Loc::Dir(samples.join("Pictures")))); // i18n-ignore: a folder's name
            }
            Do::Choose | Do::Large => self.with_tab(id, |app, t| {
                let at = (0..t.view.len()).find(|&n| t.entries[t.view[n] as usize].key() == PHOTO);
                let Some(at) = at else {
                    done = false;
                    return;
                };
                t.sel = HashSet::from([PHOTO.to_string()]);
                t.cursor = Some(at);
                app.update_sel_info(t);
                if matches!(what, Do::Large) && app.quick_look.is_none() {
                    app.toggle_quick_look(t);
                }
            }),
            Do::Type => {
                const WORD: &str = "invoice"; // i18n-ignore: what's typed
                let n = if crate::motion::still() { WORD.len() } else { ((t / 0.17) as usize + 1).min(WORD.len()) };
                self.with_tab(id, |app, t| {
                    if t.query != WORD[..n] {
                        t.query = WORD[..n].into();
                        app.query_changed(t);
                    }
                });
                done = n == WORD.len();
            }
            Do::Run => i.running = Some(ctx.input(|i| i.time)),
            Do::Panel => {
                if !self.activity.open {
                    self.toggle_activity();
                }
            }
        }
        done
    }

    /// At the end of a frame: everything around the app.
    pub(super) fn intro_around(&mut self, ctx: &egui::Context) {
        let Some(mut i) = self.intro.take() else { return };
        if let Some(all) = i.downloads.take() {
            self.downloads.all = all;
        }
        let Some(place) = i.place else {
            self.intro = Some(i);
            return;
        };
        let k = place.k;
        let (gone, leaving) = (i.leaves.map_or(0.0, |l| l.1), i.leaves.is_some());
        // what was chosen has no activity or Git: then there's nothing to say about them
        let s = &self.settings;
        let steps: Vec<Step> = STEPS.into_iter().filter(|p| match p {
            Step::Folders => cfg!(windows) && !crate::integration::is_elevated(),
            Step::Activity => s.activity,
            Step::Git => s.git && (leaving || i.samples.as_ref().is_none_or(|d| d.join(PROJECT).exists())),
            Step::Tabs => !s.no_tabs,
            _ => true,
        }).collect();
        let at = steps.iter().position(|p| *p == i.step).unwrap_or(0);

        let (mut go, mut over, mut pick) = (None, false, None);
        for key in std::mem::take(&mut i.keys) {
            match key {
                Key::Escape => over = true,
                Key::ArrowRight | Key::Enter | Key::Space => go = Some(at + 1),
                Key::ArrowLeft => go = at.checked_sub(1),
                _ => {}
            }
        }
        let area = egui::Area::new(egui::Id::unique("intro")).order(egui::Order::Tooltip).fixed_pos(egui::Pos2::ZERO).constrain_to(place.window);
        area.show(ctx, |ui| {
            ui.set_min_size(place.window.size());
            ui.set_opacity(1.0 - (gone * 2.5).min(1.0));
            self.bare_title(ui, place.window, k);
            let (title, text) = words_of(i.step);
            let mut words = ui.new_child(egui::UiBuilder::new().max_rect(place.words));
            if i.step == Step::Welcome {
                let (r, _) = words.allocate_exact_size(vec2(72.0, 72.0) * k, Sense::hover());
                paint_logo(words.painter(), r);
                words.add_space(14.0 * k);
            }
            words.add(egui::Label::new(egui::RichText::new(tr(title)).size(24.0 * k).strong()).wrap());
            words.add_space(8.0 * k);
            words.add(egui::Label::new(egui::RichText::new(tr(text)).size(14.0 * k).color(DIM())).wrap());
            if i.step == Step::Look {
                words.add_space(14.0 * k);
                // its room is there whether it's shown or not, so that nothing moves
                let more = if shell::has_mica() { 44.0 * k } else { 0.0 };
                pick = self.intro_presets(&mut words, &i, k, more);
                if more > 0.0 && self.settings.wants_mica() && !leaving {
                    words.add_space(4.0 * k);
                    if choice(&mut words, &mut self.settings.explorer_mica_bar, "explorer_mica_bar", tr("Through the tab in front too"), k) {
                        self.apply_theme();
                        self.save_settings();
                    }
                }
            } else if !leaving {
                words.add_space(18.0 * k);
                self.intro_setup(&mut words, i.step, k);
            }

            let foot = place.foot;
            let last = at + 1 == steps.len();
            // all as wide as the longest of them
            let widest = [tr("Skip"), tr("Next"), tr("Back")].map(|l| ui.painter().layout_no_wrap(l.to_string(), FontId::proportional(13.5), TEXT()).size().x).into_iter().fold(0.0, f32::max);
            let (size, gap) = (vec2((widest + 30.0).max(96.0), 32.0) * k, 10.0 * k);
            let x = |n: f32| pos2(foot.right() - n * size.x - (n - 1.0) * gap, foot.center().y - size.y / 2.0);
            let plain = plain();
            let main = (ACCENT(), if own() { on_accent(pal().dark) } else { Color32::WHITE });
            // at the end there's nothing left to skip, and the one button takes the place of both
            if last {
                over |= push(ui, x(2.0), vec2(2.0 * size.x + gap, size.y), tr("Done"), main, k);
            } else {
                over |= push(ui, x(2.0), size, tr("Skip"), plain, k);
                if push(ui, x(1.0), size, tr("Next"), main, k) {
                    go = Some(at + 1);
                }
            }
            if at > 0 && push(ui, x(3.0), size, tr("Back"), plain, k) {
                go = Some(at - 1);
            }
            if let Some(n) = topics(ui, foot, &steps, at, k) {
                go = Some(n);
            }
        });
        self.intro_over(ctx, &mut i, place);

        if let Some(which) = pick {
            i.chosen = which;
            match (which, &i.before) {
                (Some(which), _) => self.use_preset(which),
                (None, Some((text, _))) => {
                    self.adopt(Settings::load_from(Some(text.clone())), String::new());
                    self.save_settings();
                }
                _ => {}
            }
        }
        match go.map(|n| steps.get(n)) {
            Some(Some(step)) => (i.step, i.since, i.beat) = (*step, None, 0),
            Some(None) => over = true,
            None => {}
        }
        if over && !leaving {
            self.end_intro(&mut i);
            i.leaves = Some((ctx.input(|i| i.time), 0.0));
            self.settings.intro_seen = true;
            self.save_settings();
        }
        self.intro = Some(i);
        if leaving {
            ctx.request_repaint();
        }
        if go.is_some() || over || pick.is_some() {
            ctx.request_repaint();
        }
    }

    /// The window as it was before, and the samples go.
    fn end_intro(&mut self, i: &mut Intro) {
        self.intro_ready(i);
        std::mem::take(&mut i.tabs).into_iter().for_each(|id| self.drop_tab(id));
        self.active = self.tabs.iter().position(|t| t.id == i.back).unwrap_or(0);
        if self.settings.two_panes {
            self.set_panes(true, None);
        }
        if let Some(dir) = i.samples.take() {
            forget(dir);
        }
    }

    /// The window closes in the middle of it. It comes again next time.
    pub(super) fn leave_intro(&mut self) {
        if let Some(mut i) = self.intro.take().filter(|i| i.leaves.is_none()) {
            self.end_intro(&mut i);
        }
    }

    /// Under the app: the ground it all lies on, and its shadow.
    pub(super) fn intro_ground(&self, ctx: &egui::Context) {
        let Some(place) = self.intro.as_ref().and_then(|i| i.place) else { return };
        let mut p = ctx.layer_painter(egui::LayerId::background());
        p.set_clip_rect(place.window);
        p.rect_filled(place.window, CornerRadius::ZERO, CHROME());
        if CHROME().is_opaque() {
            let shadow = egui::epaint::Shadow { offset: [0, 10], blur: 34, spread: 0, color: Color32::from_black_alpha(if pal().dark { 120 } else { 50 }) };
            let corner = CornerRadius::same(self.intro.as_ref().map_or(0, Intro::corner));
            p.add(shadow.as_shape(place.app, corner));
            p.rect_filled(place.app, corner, if own() { CHROME() } else { BG() });
        }
    }

    /// Over the app: its edge, a key that's pressed, and the pointer that seems to do it.
    fn intro_over(&mut self, ctx: &egui::Context, i: &mut Intro, place: Place) {
        let now = ctx.input(|i| i.time);
        let mut p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("intro-over")));
        p.set_clip_rect(place.window);
        let app = place.app;
        // what fills it to its corners is taken back there. The lower ones lie in the shadow
        if CHROME().is_opaque() && (!own() || self.quick_look.is_some()) {
            for (c, dir) in [(app.left_top(), vec2(1.0, 1.0)), (app.right_top(), vec2(-1.0, 1.0)), (app.left_bottom(), vec2(1.0, -1.0)), (app.right_bottom(), vec2(-1.0, -1.0))] {
                let r = f32::from(i.corner());
                let middle = c + dir * r;
                let arc = (0..=8).map(|n| std::f32::consts::FRAC_PI_2 * n as f32 / 8.0).map(|a| middle - vec2(a.cos() * dir.x, a.sin() * dir.y) * r);
                let arc: Vec<_> = arc.collect();
                arc.windows(2).for_each(|w| { p.add(egui::Shape::convex_polygon(vec![c, w[0], w[1]], mix(CHROME(), Color32::BLACK, if dir.y < 0.0 { 0.1 } else { 0.03 }), Stroke::NONE)); });
            }
        }
        // over Mica nothing can be taken back: what's filled to its corners has them
        let (round, clear) = (i.corner(), !CHROME().is_opaque());
        let (high, low) = (if clear && self.quick_look.is_some() { 0 } else { round }, if clear && (!own() || self.quick_look.is_some()) { 0 } else { round });
        p.rect_stroke(app, CornerRadius { nw: high, ne: high, sw: low, se: low }, Stroke::new(1.0_f32, LINE()), StrokeKind::Inside);
        if i.leaves.is_some() {
            return;
        }

        let (all, t) = (beats(i.step), i.since.map_or(-1.0, |s| (now - s) as f32));
        let key = match i.step {
            Step::Tabs => Some(("pane", 3.2)),
            Step::Preview => Some(("quicklook", 3.4)),
            _ => None,
        };
        if let Some((name, at)) = key.filter(|k| t > k.1 - 0.5 && t < k.1 + 1.6).map(|k| (self.keys.text(k.0), k.1)).filter(|k| !k.0.is_empty()) {
            let g = p.layout_no_wrap(name, FontId::proportional(17.0), TEXT());
            let r = Rect::from_center_size(app.center_bottom() - vec2(0.0, 46.0 - if t > at && t < at + 0.15 { 2.0 } else { 0.0 }), g.size() + vec2(38.0, 20.0));
            p.add(ctx.global_style().visuals.popup_shadow.as_shape(r, CornerRadius::same(9)));
            p.rect(r, CornerRadius::same(9), RAISED(), Stroke::new(1.0_f32, LINE()), StrokeKind::Inside);
            p.galley(r.center() - g.size() / 2.0, g, TEXT());
        }

        // it's there by the time something happens
        let next = all.get(i.beat).filter(|b| t >= b.0 - 0.8).or_else(|| all.get(i.beat.wrapping_sub(1)));
        let to = next.and_then(|b| if b.1 == "list" { Some(self.list_area) } else { find(ctx, b.1) }).map(|r| r.center());
        if let Some(to) = to {
            i.pointer.get_or_insert(Glide { from: app.center() + vec2(60.0, 120.0), to, since: now }).go(to, now);
        } else if all.is_empty() {
            i.pointer = None;
        }
        let Some(g) = i.pointer.filter(|_| !matches!(i.step, Step::Welcome | Step::Look)) else { return };
        let tip = g.at(now);
        if tip != g.to || t < 6.0 {
            ctx.request_repaint();
        }
        if i.carries {
            let g = p.layout_no_wrap(FOLDER.into(), FontId::proportional(13.0), TEXT());
            let r = Rect::from_min_size(tip + vec2(14.0, 14.0), g.size() + vec2(46.0, 14.0));
            p.add(ctx.global_style().visuals.popup_shadow.as_shape(r, CornerRadius::same(8)));
            p.rect(r, CornerRadius::same(8), RAISED(), Stroke::new(1.0_f32, LINE()), StrokeKind::Inside);
            command(&p, r.left_center() + vec2(18.0, 0.0), I_FOLDER, 14.0, DIM(), true);
            p.galley(pos2(r.left() + 34.0, r.center().y - g.size().y / 2.0), g, TEXT());
        }
        // the arrow every system has, in two parts as the whole isn't convex
        let shape = |pts: &[[f32; 2]]| pts.iter().map(|q| tip + vec2(q[0], q[1]) * 1.2).collect::<Vec<_>>();
        p.add(egui::Shape::convex_polygon(shape(&[[0.0, 0.0], [0.0, 17.0], [4.9, 12.2], [12.2, 12.2]]), Color32::WHITE, Stroke::NONE));
        p.add(egui::Shape::convex_polygon(shape(&[[3.6, 12.2], [6.8, 19.4], [9.6, 18.2], [6.9, 12.2]]), Color32::WHITE, Stroke::NONE));
        p.add(egui::Shape::closed_line(shape(&[[0.0, 0.0], [0.0, 17.0], [4.0, 13.2], [6.8, 19.4], [9.6, 18.2], [6.9, 12.2], [12.2, 12.2]]), Stroke::new(1.3_f32, Color32::BLACK)));
    }

    /// What can be set up in a step, beside what it says. It's the same as in Settings, and counts at once.
    fn intro_setup(&mut self, ui: &mut Ui, step: Step, k: f32) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut ch = false;
        match step {
            Step::Folders => {
                ch |= choice(ui, &mut self.settings.exp_folders, "exp_folders", tr("Open folders in Daleris"), k);
                ch |= choice(ui, &mut self.settings.exp_win_e, "exp_win_e", tr("Win + E opens Daleris"), k);
            }
            Step::Downloads => {
                let (here, store) = self.browsers_here();
                if here.is_empty() {
                    return;
                }
                ch |= choice(ui, &mut self.settings.browser_downloads, "browser_downloads", tr("Take over downloads from the browser"), k);
                ui.add_space(8.0 * k);
                if action(ui, tr("Get the extension"), k) {
                    downloads_page::open_extension(store);
                }
            }
            // only there with Git installed
            Step::Git => {
                let folder = self.projects_folder().display().to_string();
                ui.add(egui::Label::new(egui::RichText::new(tr("Folder for projects")).size(14.0 * k)).wrap());
                ui.add_space(3.0 * k);
                ui.add(egui::Label::new(egui::RichText::new(&folder).monospace().size(12.0 * k).color(DIM())).truncate());
                ui.add_space(10.0 * k);
                if !policy::is_fixed("git_projects") && action(ui, tr("Choose folder…"), k) {
                    self.pick_projects_folder();
                }
            }
            _ => {}
        }
        if ch {
            self.save_settings();
        }
    }

    /// The presets one below the other, each with a small picture of its look. The app shows the one that was clicked. Gives
    /// that back, None in it for the settings as they were.
    fn intro_presets(&mut self, ui: &mut Ui, i: &Intro, k: f32, below: f32) -> Option<Option<Preset>> {
        let mut all: Vec<(Option<Preset>, &str)> = Preset::offered().map(|(p, name, _)| (Some(p), name)).collect();
        if i.before.is_some() {
            all.insert(0, (None, tr("As it is now")));
        }
        let (now, accent) = (pal(), self.settings.colours().accent);
        let buttons = crate::theme::window_buttons(&self.settings.window_buttons);
        let gap = 4.0 * k;
        let h = ((ui.available_height() - below + gap) / all.len() as f32 - gap).clamp(32.0 * k, 66.0 * k);
        let pic = vec2((h - 12.0 * k) * 1.7, h - 12.0 * k);
        let mut picked = None;
        ui.spacing_mut().item_spacing.y = gap;
            for (which, name) in all {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
                let on = i.chosen == which;
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
                if on || resp.hovered() {
                    ui.painter().rect_filled(r, CornerRadius::same((by_look(6.0, 12.0) * k) as u8), TEXT().gamma_multiply(if on { 0.1 } else { 0.05 }));
                }
                let palette = match (which, &i.before) {
                    (None, Some((_, was))) => *was,
                    (None, None) => now,
                    (Some(p), _) => {
                        let mut c = Settings::look(matches!(p, Preset::Explorer | Preset::Enhanced), now.dark, accent);
                        if p == Preset::Mica {
                            // a little of the picture behind the window
                            c.chrome = mix(c.chrome, accent, 0.22);
                        }
                        c
                    }
                };
                let at = Rect::from_min_size(r.min + vec2(6.0, 6.0) * k, pic);
                miniatures::window(ui.painter(), at, miniatures::Mini { palette, tabs: true, dots: miniatures::mac_buttons(self.settings.title_custom), buttons: buttons.clone() });
                // the preview, which is what the first one goes without
                if !matches!(which, None | Some(Preset::Explorer)) {
                    let pane = Rect::from_min_max(at.lerp_inside(vec2(0.7, if palette.explorer { 0.2 } else { 0.36 })), at.max - vec2(2.0, 2.0));
                    ui.painter().rect_filled(pane, CornerRadius::same(3), if palette.explorer { palette.panel } else { palette.side });
                    let pic = pane.shrink(3.0).with_max_y(pane.center().y + 3.0);
                    ui.painter().rect_filled(pic, CornerRadius::same(2), Color32::from_rgb(255, 201, 138));
                    ui.painter().rect_filled(pic.with_min_y(pic.center().y), CornerRadius { nw: 0, ne: 0, sw: 2, se: 2 }, Color32::from_rgb(47, 127, 147));
                }
                let g = wrapped(ui.painter(), name.to_string(), FontId::proportional(14.0 * k), TEXT(), r.right() - at.right() - 20.0 * k, 2);
                ui.painter().galley(pos2(at.right() + 12.0 * k, r.center().y - g.size().y / 2.0), g, TEXT());
                if resp.clicked() {
                    picked = Some(which);
                }
            }
        picked
    }
}

/// The colours of a button that isn't the main one. It lies on the ground, whose own colour it would have.
fn plain() -> (Color32, Color32) {
    (by_look(CONTROL(), GROUND_HOVER()), TEXT())
}

/// One of a step's settings: its name, and a switch. Whether it was clicked.
fn choice(ui: &mut Ui, on: &mut bool, key: &str, name: &str, k: f32) -> bool {
    let free = !policy::is_fixed(key);
    let wide = ui.available_width();
    let g = wrapped(ui.painter(), name.to_string(), FontId::proportional(14.0 * k), TEXT(), wide - 52.0 * k, 3);
    let (r, _) = ui.allocate_exact_size(vec2(wide, g.size().y.max(22.0 * k) + 14.0 * k), Sense::hover());
    ui.painter().galley(pos2(r.left(), r.center().y - g.size().y / 2.0), g, TEXT());
    let at = Rect::from_center_size(pos2(r.right() - 20.0 * k, r.center().y), vec2(40.0, by_look(20.0, 22.0)) * k);
    let mut right = ui.new_child(egui::UiBuilder::new().max_rect(at).id_salt(("intro-choice", key)));
    let sw = right.add_enabled_ui(free, |ui| settings_page::switch_sized(ui, Some(*on), name, k)).inner;
    let flip = free && sw.clicked();
    *on ^= flip;
    flip
}

/// A button below them.
fn action(ui: &mut Ui, name: &str, k: f32) -> bool {
    let w = ui.painter().layout_no_wrap(name.to_string(), FontId::proportional(13.5 * k), TEXT()).size().x + 32.0 * k;
    let (r, _) = ui.allocate_exact_size(vec2(w.min(ui.available_width()), 32.0 * k), Sense::hover());
    push(ui, r.min, r.size(), name, plain(), k)
}

/// A button as large as those of a window of this size are, in `k` times the points: its fill and the colour of its words.
fn push(ui: &mut Ui, at: egui::Pos2, size: egui::Vec2, text: &str, (fill, words): (Color32, Color32), k: f32) -> bool {
    let r = Rect::from_min_size(at, size);
    let g = truncated(ui, text, FontId::proportional(13.5 * k), words, size.x - 12.0 * k);
    let resp = ui.interact(r, ui.scope_id().with(("intro-button", text)), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    let round = CornerRadius::same((by_look(6.0, 16.0) * k) as u8);
    ui.painter().rect_filled(r, round, fill);
    ui.painter().rect_filled(r, round, TEXT().gamma_multiply(if resp.is_pointer_button_down_on() { 0.16 } else if resp.hovered() { 0.08 } else { 0.0 }));
    if fill != ACCENT() {
        ui.painter().rect_stroke(r, round, edge(), StrokeKind::Inside);
    }
    ui.painter().galley(r.center() - g.size() / 2.0, g, words);
    resp.clicked()
}

/// The two topics, setting it up and looking around, each with a bar for every step. Gives back the step that was clicked.
fn topics(ui: &mut Ui, foot: Rect, steps: &[Step], at: usize, k: f32) -> Option<usize> {
    let mut picked = None;
    let mut x = foot.left();
    for (n, name) in [tr("Settings"), tr("Introduction")].into_iter().enumerate() {
        // the welcome belongs to neither
        let of: Vec<usize> = (0..steps.len()).filter(|&i| steps[i] != Step::Welcome && matches!(steps[i], Step::Look | Step::Folders) == (n == 0)).collect();
        let here = of.contains(&at);
        let g = ui.painter().layout_no_wrap(name.to_string(), FontId::proportional(13.0 * k), if here { TEXT() } else { DIM() });
        let gap = 4.0 * k;
        let w = (g.size().x).max(of.len() as f32 * 18.0 * k - gap);
        let top = Rect::from_min_size(pos2(x, foot.top()), vec2(w, 24.0 * k));
        let resp = ui.interact(top, ui.scope_id().with(("intro-topic", n)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, here, name));
        ui.painter().galley(pos2(x, top.center().y - g.size().y / 2.0), g, TEXT());
        if resp.clicked() {
            picked = of.first().copied();
        }
        let each = (w + gap) / of.len() as f32;
        for (m, &i) in of.iter().enumerate() {
            let r = Rect::from_min_size(pos2(x + each * m as f32, top.bottom()), vec2(each - gap, 16.0 * k));
            let resp = ui.interact(r.expand2(vec2(gap / 2.0, 0.0)), ui.scope_id().with(("intro-step", i)), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, i == at, tr(words_of(steps[i]).0)));
            let line = Rect::from_center_size(r.center(), vec2(r.width(), 4.0 * k));
            // what was seen already stays a little stronger than what's to come
            let col = if i == at { TEXT() } else if resp.hovered() || i < at { DIM() } else { by_look(FAINT().gamma_multiply(0.6), TRACK()) };
            ui.painter().rect_filled(line, CornerRadius::same((2.0 * k).round() as u8), col);
            if resp.clicked() {
                picked = Some(i);
            }
        }
        x += w + 28.0 * k;
    }
    picked
}

/// Told by `Do::Branch`, and heard by the branch's button, whose menu opens then.
pub(super) fn branch_id() -> egui::Id {
    egui::Id::unique("intro-branch")
}

/// Downloads that are only there to show what they look like, `t` seconds after the first of them began.
fn downloads(t: f32) -> Vec<(Want, Now)> {
    const MB: u64 = 1 << 20;
    let one = |name: &str, size: u64, part: f32| {
        let state = if part < 1.0 { State::Running } else { State::Done };
        let got = (size as f32 * part) as u64;
        let now = Now { state, file: PathBuf::from(name), size, got, speed: if part < 1.0 { 48 * MB } else { 0 }, connections: 8, resumes: true, ..Default::default() };
        (Want { id: format!("intro-{name}"), url: format!("https://example.com/{name}"), name: name.into(), ..Default::default() }, now)
    };
    let part = |from: f32, takes: f32| if crate::motion::still() { 0.6 } else { (from + t / takes).min(0.97) };
    vec![one("video-course.zip", 1_900 * MB, part(0.08, 11.0)), one("setup.exe", 640 * MB, part(0.3, 16.0)), one("slides.pdf", 12 * MB, 1.0)]
}

/// Files to show it with, in a folder of their own among the temporary ones.
fn samples(git: bool) -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("daleris-{}", std::process::id())).join(tr("Examples"));
    let project = dir.join(PROJECT);
    for d in ["Pictures", "invoices", PROJECT] { // i18n-ignore: folder names
        std::fs::create_dir_all(dir.join(d))?;
    }
    let text = "The invoice for March is paid.\nThe one for April comes next week.\n"; // i18n-ignore: what's in a sample file
    for (name, text) in [("notes.txt", text), ("invoice-march.txt", text), ("invoices/january.txt", text), ("invoices/february.txt", text), ("budget.csv", "month,amount\njanuary,420\nfebruary,380\nmarch,455\n"), ("project/main.rs", "fn main() {\n    println!(\"hello\");\n}\n"), ("project/readme.md", "# Example\n")] { // i18n-ignore: file names
        std::fs::write(dir.join(name), text)?;
    }
    for (name, sky, sea) in [(PHOTO, [255, 201, 138], [47, 127, 147]), ("Pictures/evening.png", [196, 128, 150], [52, 62, 104]), ("Pictures/morning.png", [176, 214, 236], [64, 132, 120])] { // i18n-ignore: file names
        save_png(&dir.join(name), &shore(sky, sea))?;
    }
    if git {
        // nothing of the person's own setup, so that it can't ask for anything
        let run = |args: &[&str]| {
            let mut c = crate::update::hidden("git");
            c.current_dir(&project).args(["-c", "user.name=Daleris", "-c", "user.email=daleris@localhost", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=none", "-c", "init.defaultBranch=main"]).args(args); // i18n-ignore: what git is told
            c.stdin(std::process::Stdio::null()).output().is_ok_and(|o| o.status.success())
        };
        if run(&["init", "-q"]) && run(&["add", "."]) && run(&["commit", "-q", "-m", "start"]) {
            std::fs::write(project.join("main.rs"), "fn main() {\n    println!(\"hello again\");\n}\n")?; // i18n-ignore: what's in a sample file
            std::fs::write(project.join("new.txt"), text)?;
        } else {
            std::fs::remove_dir_all(&project)?;
        }
    } else {
        std::fs::remove_dir_all(&project)?;
    }
    Ok(dir)
}

fn forget(samples: PathBuf) {
    bg::spawn("intro-samples", move || {
        // the folder above is only there for them
        if let Some(Err(e)) = samples.parent().map(std::fs::remove_dir_all) {
            log::warn!("the introduction's samples stay: {e}");
        }
    });
}

/// A picture of the sea with the sun over it.
fn shore(sky: [u8; 3], sea: [u8; 3]) -> egui::ColorImage {
    const SIZE: [usize; 2] = [960, 640];
    let shade = |c: [u8; 3], by: f32| { let [r, g, b] = c.map(|v| (f32::from(v) * by).min(255.0) as u8); Color32::from_rgb(r, g, b) };
    let pixels = (0..SIZE[0] * SIZE[1]).map(|n| {
        let (x, y) = ((n % SIZE[0]) as f32, (n / SIZE[0]) as f32);
        let wave = 6.0 * (x / 90.0).sin() + 3.0 * (x / 37.0).sin();
        match y {
            y if y < 330.0 && (x - 620.0).hypot(y - 265.0) < 82.0 => Color32::from_rgb(255, 241, 201),
            y if y < 330.0 => shade(sky, 0.86 + 0.14 * y / 330.0),
            y if y < 470.0 + wave => shade(sea, 0.85 + 0.5 * (y - 330.0) / 140.0),
            y if y < 480.0 + wave * 1.4 => Color32::WHITE,
            y => shade([239, 217, 174], 1.0 - 0.1 * (y - 480.0) / 160.0),
        }
    });
    egui::ColorImage::new(SIZE, pixels.collect())
}

/// A step's title and what it says. Shown with `tr`.
fn words_of(step: Step) -> (&'static str, &'static str) {
    match step {
        Step::Welcome => (tx("Welcome to Daleris"), tx("A file explorer with tabs, search as you type, and one place for everything that's running. Here's a short look around.")),
        Step::Look => (tx("Choose how it looks"), tx("Each one sets up the look, the bars and the features in one go. All of it can be changed later in Settings.")),
        Step::Folders => (tx("Let folders open here"), tx("Folders on the desktop, in Start and from other apps can open in Daleris instead of File Explorer. That's for your account only, and Settings takes it back at any time.")),
        Step::Tabs => (tx("Tabs and two panes"), tx("Each folder can have a tab of its own. Put two side by side, and drag files from one to the other.")),
        Step::Search => (tx("Search as you type"), tx("The list follows every letter. It can look in the folders below and inside files as well.")),
        Step::Preview => (tx("See it without opening it"), tx("The preview pane shows pictures, text and code beside the list. The space bar shows them large, over the window.")),
        Step::Activity => (tx("Everything that's running"), tx("Copying, downloads and Git share one ring beside the search box. A click shows each of them, with pause, stop and undo.")),
        Step::Downloads => (tx("Downloads come here too"), tx("With the browser extension, Daleris takes over what the browser downloads, over several connections at once. An interrupted download goes on where it stopped.")),
        Step::Places => (tx("Your places at the side"), tx("Drag a folder to the sidebar to keep it at hand. Servers with SFTP, FTP or WebDAV open like any other folder.")),
        Step::Git => (tx("Git beside your files"), tx("What changed is marked in the list. The branch button switches branches, fetches, pulls and pushes.")),
        Step::Own => (tx("Make it yours"), tx("The right-click menu, the bars, the sidebar, the keys and the icons can all be changed in Settings. This introduction is there too, under General.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_comes_once_and_only_on_a_first_start() {
        let fresh = Settings::load_from(None);
        assert!(fresh.intro && !fresh.intro_seen);
        let again = Settings::load_from(Some(fresh.text(&[])));
        assert!(fresh.fresh && !again.intro_seen && !again.fresh, "closed half way, it comes again, and what was chosen stays");
        assert!(Settings::load_from(Some("version=4\ntheme=1\n".into())).intro_seen, "not after an update");
        let mut done = fresh;
        done.intro_seen = true;
        assert!(Settings::load_from(Some(done.text(&[]))).intro_seen);
    }

    #[test]
    fn what_an_administrator_suggests_goes_before_the_first_preset() {
        policy::HERE.set(Some(Arc::new(policy::Policy { recommended: vec![("look", "daleris".to_string())], ..Default::default() })));
        let mut s = Settings::load_from(None);
        s.first_preset();
        assert!(!s.explorer && s.activity && s.transfer_window == "none", "the look is theirs, the rest is the preset's");
        policy::HERE.set(None);
    }

    #[test]
    fn an_administrator_keeps_it_away() {
        for (fixed, recommended) in [(vec![("intro", "0".to_string())], vec![]), (vec![], vec![("intro", "0".to_string())])] {
            policy::HERE.set(Some(Arc::new(policy::Policy { fixed, recommended, ..Default::default() })));
            assert!(!Settings::load_from(None).intro);
        }
        policy::HERE.set(None);
    }
}
