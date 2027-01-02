//! The small window for what the browser hands over, `daleris --download-window`: it says that it's on its way and where
//! it goes, and when it's there. A process of its own, as often no other window is open then. There's one for all of
//! them. What it knows and asks for is in the files of `crate::download`, as for every other window.

use std::sync::Mutex;

use super::downloads_page::{detail, part, state, title, WORTH_ASKING};
use super::ops::file_name;
use super::settings_page::{button, small_btn};
use super::transfers::into_corner;
use super::*;
use crate::download::{self, Go, Now, State, Want};
use crate::fetch::{astray, from_browser};

const WIDTH: f32 = 420.0;
/// So long after a change of its size it's put into its corner again.
const GROWS: Duration = Duration::from_millis(600);
/// This many finished ones stay in it at the most.
const KEPT: usize = 2;

/// Shows the download with this id, in the window that's there or in a new one. Touches the disk.
pub fn start(id: &str) {
    if cfg!(test) || Settings::load().download_window == "none" {
        return;
    }
    if let Err(e) = crate::fetch::start_apart(&["--download-window", id]) {
        log::warn!("no window for a download: {e}");
    }
}

/// What's known of them, for the window and for the one who looks at the disk.
#[derive(Default)]
struct Shelf {
    all: Vec<(Want, Now)>,
    /// put away while they were under way: they come back when they're done
    later: HashSet<String>,
    /// put away for good
    gone: HashSet<String>,
    /// only those that are done are shown
    at_the_end: bool,
    ctx: Option<egui::Context>,
    hwnd: isize,
}

/// Whether there's nothing more to wait for: it's there, it failed, or somebody has to choose first.
fn settled(w: &Want, n: &Now) -> bool {
    w.go == Go::Look || matches!(state(w, n), State::Done | State::Failed | State::Sharing) && !astray(w, n)
}

impl Shelf {
    fn take(&mut self, all: Vec<(Want, Now)>, since: &str) {
        self.all = all.into_iter().filter(|(w, _)| from_browser(w) && w.go != Go::Remove && w.id.as_str() >= since && !self.gone.contains(&w.id)).collect();
        // the newest are first
        let old: Vec<String> = self.all.iter().filter(|(w, n)| settled(w, n)).skip(KEPT).map(|d| d.0.id.clone()).collect();
        self.all.retain(|d| !old.contains(&d.0.id));
        self.gone.extend(old);
    }

    fn cards(&self) -> Vec<(Want, Now)> {
        self.all.iter().filter(|(w, n)| settled(w, n) || !self.at_the_end && !self.later.contains(&w.id)).cloned().collect()
    }

    /// Whether one that isn't shown will be.
    fn waits(&self) -> bool {
        self.all.iter().any(|(w, n)| !settled(w, n) && state(w, n) != State::Paused)
    }

    fn put_away(&mut self) {
        for (w, n) in std::mem::take(&mut self.all) {
            if settled(&w, &n) { self.gone.insert(w.id) } else { self.later.insert(w.id.clone()); self.all.push((w, n)); true };
        }
    }
}

type Shared = Arc<Mutex<Shelf>>;

fn with<T>(s: &Shared, f: impl FnOnce(&mut Shelf) -> T) -> T {
    f(&mut s.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

/// `daleris --download-window <id>`: shows that one and what comes after it, until everything was seen.
pub fn serve(id: &str) -> eframe::Result<()> {
    let Some(dir) = download::list_dir() else { return Ok(()) };
    // those of the same moment too, as two can be started in either order
    let (time, rest) = id.split_once('-').unwrap_or((id, ""));
    let since = time.parse::<u64>().map_or_else(|_| id.to_string(), |t| format!("{:013}-{rest}", t.saturating_sub(1500)));
    let s: Shared = Default::default();
    loop {
        let _ = std::fs::create_dir_all(&dir);
        let Ok(lock) = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(dir.join("window.lock")) else { return Ok(()) };
        // the one that's there looks at the same list
        if lock.try_lock().is_err() {
            return Ok(());
        }
        loop {
            let settings = Settings::load();
            crate::i18n::set(crate::i18n::Lang::from_setting(&settings.language));
            let all = download::list();
            let (show, waits) = with(&s, |s| {
                s.at_the_end = settings.download_window == "end";
                s.take(all, &since);
                (!s.cards().is_empty(), s.waits())
            });
            if show {
                window(&s, &since, settings)?;
            } else if !waits {
                break;
            }
            std::thread::sleep(Duration::from_millis(400));
        }
        // whoever came meanwhile found the lock taken, and left it to this one
        drop(lock);
        let all = download::list();
        if !with(&s, |s| {
            s.take(all, &since);
            s.waits() || !s.cards().is_empty()
        }) {
            return Ok(());
        }
    }
}

fn window(s: &Shared, since: &str, settings: Settings) -> eframe::Result<()> {
    set_logo(&settings.app_icon);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(tr("Downloads"))
        .with_app_id(daleris_integration::app::ID)
        .with_icon(Arc::new(logo_icon()))
        .with_inner_size([WIDTH, 124.0])
        .with_resizable(false)
        .with_maximize_button(false)
        // the person goes on in the browser, which keeps the keyboard
        .with_active(false);
    if !cfg!(windows) {
        viewport = viewport.with_always_on_top();
    }
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut options = eframe::NativeOptions { viewport, centered: !cfg!(windows), run_and_return: true, renderer: eframe::Renderer::Glow, ..Default::default() };
    #[cfg(windows)]
    shell::choose_renderer(&mut options);
    let (mine, since) = (s.clone(), since.to_string());
    let shown = eframe::run_native(
        daleris_integration::app::NAME, // used as its id
        options,
        Box::new(move |cc| {
            install(&cc.egui_ctx);
            crate::motion::choose(&settings.animations);
            bg::spawn("still", || crate::motion::set_system_still(crate::motion::system_still()));
            apply(&cc.egui_ctx, settings.palette());
            with(&mine, |s| s.ctx = Some(cc.egui_ctx.clone()));
            let look = mine.clone();
            bg::spawn("downloads-list", move || {
                while let Some(ctx) = with(&look, |s| s.ctx.clone()) {
                    let all = download::list();
                    if with(&look, |s| {
                        let before = std::mem::take(&mut s.all);
                        s.take(all, &since);
                        s.all != before
                    }) {
                        ctx.request_repaint();
                    }
                    std::thread::sleep(Duration::from_millis(300));
                }
            });
            let (tell, asked) = channel();
            Ok(Box::new(Window { s: mine, tell, asked, last: Vec::new(), sure: None, height: 0.0, grows: Instant::now() + GROWS, put: None, moved: false, size: (0, 0) }))
        }),
    );
    #[cfg(windows)]
    shell::see_off(with(s, |s| s.hwnd));
    with(s, |s| (s.ctx, s.hwnd) = (None, 0));
    shown
}

struct Window {
    s: Shared,
    /// a folder that was chosen for one
    tell: Sender<(String, PathBuf)>,
    asked: Receiver<(String, PathBuf)>,
    /// what it showed last, which stays in it while it closes
    last: Vec<(Want, Now)>,
    /// one that's about to be given up, with a lot of it here already
    sure: Option<String>,
    height: f32,
    /// until then it may still be growing, and the system says where it was a moment ago
    grows: Instant,
    /// where it was put in its corner
    put: Option<(i32, i32)>,
    /// the person has moved it away from there
    moved: bool,
    /// as large as the system says it is
    size: (u32, u32),
}

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        #[cfg(windows)]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(RawWindowHandle::Win32(h)) = frame.window_handle().map(|h| h.as_raw()) {
                // Windows opens it behind the window in front, as it doesn't take the keyboard
                if with(&self.s, |s| std::mem::replace(&mut s.hwnd, h.hwnd.get())) == 0 {
                    shell::raise(h.hwnd.get());
                }
            }
        }
        let ctx = ui.ctx().clone();
        while let Ok((id, folder)) = self.asked.try_recv() {
            self.want(&id, |w| w.folder = folder);
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            with(&self.s, Shelf::put_away);
        } else {
            let cards = with(&self.s, |s| s.cards());
            if cards.is_empty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                self.last = cards;
            }
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG())).show(ui, |ui| {
            // the margin inside, so the scroll bar is beside the cards and not on them
            let list = egui::ScrollArea::vertical().show(ui, |ui| {
                egui::Frame::new().inner_margin(16).show(ui, |ui| {
                    ui.set_width(WIDTH - 32.0);
                    for (i, (w, n)) in self.last.clone().iter().enumerate() {
                        if i > 0 {
                            ui.add_space(10.0);
                            ui.separator();
                            ui.add_space(10.0);
                        }
                        ui.push_id(&w.id, |ui| self.card(ui, w, n));
                    }
                });
            });
            let height = list.content_size.y.clamp(100.0, 560.0).ceil();
            if (height - self.height).abs() > 0.5 {
                self.height = height;
                self.grow(frame);
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(WIDTH, height)));
            }
        });
        // the new size is there a while later
        let size = frame.winit_window().map_or((0, 0), |w| w.outer_size().into());
        if std::mem::replace(&mut self.size, size) != size {
            self.grow(frame);
        }
        if Instant::now() < self.grows {
            if !self.moved {
                self.put = None;
                into_corner(frame, (true, true), &mut self.put, with(&self.s, |s| s.hwnd));
            }
            ctx.request_repaint_after(Duration::from_millis(30));
        }
    }
}

impl Window {
    fn grow(&mut self, frame: &eframe::Frame) {
        if Instant::now() >= self.grows {
            // some window managers count the frame in and others don't, so a little off is still where it was put
            let at = frame.winit_window().and_then(|w| w.outer_position().ok());
            self.moved = self.put.zip(at).is_some_and(|((x, y), p)| (p.x - x).abs().max((p.y - y).abs()) > 50);
        }
        self.grows = Instant::now() + GROWS;
    }

    /// Asks for something else with one, and shows it at once.
    fn want(&mut self, id: &str, change: impl FnOnce(&mut Want)) {
        let changed = with(&self.s, |s| {
            let w = &mut s.all.iter_mut().find(|d| d.0.id == id)?.0;
            change(w);
            Some(w.clone())
        });
        if let Some(w) = changed {
            bg::spawn("download-want", move || {
                if let Err(e) = download::put(&w) {
                    log::error!("a download couldn't be changed: {e}");
                }
            });
        }
    }

    fn done_with(&self, id: &str) {
        with(&self.s, |s| {
            s.gone.insert(id.to_string());
            s.all.retain(|d| d.0.id != id);
        });
    }

    fn card(&mut self, ui: &mut Ui, w: &Want, n: &Now) {
        let (s, over) = (state(w, n), settled(w, n));
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if over {
                    if small_btn(ui, I_CLOSE, tr("Close")) {
                        self.done_with(&w.id);
                    }
                    if cfg!(windows) && matches!(s, State::Done | State::Sharing) {
                        let can = crate::check::sandbox() == crate::check::Sandbox::Ready;
                        let r = ui.add_enabled_ui(can, |ui| small_btn(ui, I_SHIELD, tr("Open in sandbox")));
                        if !can {
                            ui.interact(r.response.rect, ui.scope_id().with(("sandbox", &w.id)), Sense::hover()).on_hover_text(format!("{}\n{}", tr("Open in sandbox"), check_page::why_not()));
                        } else if r.inner {
                            let file = n.file.clone();
                            bg::spawn("sandbox", move || {
                                if let Err(e) = crate::check::open_in_sandbox(&[file], Settings::load().sandbox_network) {
                                    log::error!("the sandbox couldn't be opened: {e}");
                                }
                            });
                        }
                    }
                } else if matches!(s, State::Queued | State::Running) {
                    if small_btn(ui, I_PAUSE, tr("Pause")) {
                        self.want(&w.id, |w| w.go = Go::Pause);
                    }
                } else if s == State::Paused && small_btn(ui, I_PLAY, tr("Continue")) {
                    self.want(&w.id, |w| w.go = Go::Run);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(title(w, n)).strong()).truncate());
                });
            });
        });
        let sure = self.sure.as_ref() == Some(&w.id) && !over;
        let said = if w.go == Go::Look {
            tr("A torrent: choose what you want from it").to_string()
        } else if sure {
            trf!("{size} of it are here already, and would be deleted", size = fmt_size(n.got))
        } else if over && !n.error.is_empty() && s == State::Done {
            n.error.clone()
        } else {
            // when it was is no news here
            detail(w, &Now { ended: 0, ..n.clone() })
        };
        let bad = s == State::Failed || over && !n.error.is_empty();
        ui.add(egui::Label::new(egui::RichText::new(&said).color(if bad { WARN() } else { DIM() })).truncate()).on_hover_text(&said);
        ui.add_space(8.0);
        // there in every state, so that nothing below it moves
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
        if !over {
            match part(n) {
                None if s == State::Running => chrome::shimmer(ui, bar),
                done => {
                    ui.painter().rect_filled(bar, CornerRadius::same(2), TRACK());
                    ui.painter().rect_filled(bar.with_max_x(bar.left() + bar.width() * done.unwrap_or(0.0)), CornerRadius::same(2), if s == State::Paused { FAINT() } else { ACCENT() });
                }
            }
        } else if matches!(s, State::Done | State::Sharing) {
            ui.painter().rect_filled(bar, CornerRadius::same(2), ACCENT());
        } else {
            ui.painter().rect_filled(bar, CornerRadius::same(2), TRACK());
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w.go == Go::Look {
                    if button(ui, None, tr("Choose…"), true).clicked() {
                        daleris(&[]);
                        self.done_with(&w.id);
                    }
                } else if matches!(s, State::Done | State::Sharing) && over {
                    if button(ui, None, tr("Open"), true).clicked() {
                        if n.folder { daleris(&["--path".as_ref(), n.file.as_os_str()]) } else { shell::open(&n.file) }
                        self.done_with(&w.id);
                    }
                    if button(ui, None, tr("Show in its folder"), true).clicked() {
                        daleris(&["--select".as_ref(), n.file.as_os_str()]);
                        self.done_with(&w.id);
                    }
                } else if s == State::Failed {
                    if button(ui, None, tr("Try again"), true).clicked() {
                        let tries = w.tries.max(n.tries) + 1;
                        self.want(&w.id, |w| (w.go, w.tries) = (Go::Run, tries));
                    }
                } else if sure {
                    // in the place of the button that was just clicked, so a second click does no harm
                    if button(ui, None, tr("Keep"), true).clicked() {
                        self.sure = None;
                    }
                    if button(ui, None, tr("Delete"), true).clicked() {
                        self.want(&w.id, |w| w.go = Go::Remove);
                        self.done_with(&w.id);
                    }
                } else if button(ui, None, tr("Cancel"), true).clicked() {
                    if n.got >= WORTH_ASKING {
                        self.sure = Some(w.id.clone());
                    } else {
                        self.want(&w.id, |w| w.go = Go::Remove);
                        self.done_with(&w.id);
                    }
                }
                // where it goes, which can be changed until it was put away
                if !is_torrent(w, n) && s != State::Failed {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let at = if w.folder.as_os_str().is_empty() { n.file.parent().map(Path::to_path_buf).unwrap_or_default() } else { w.folder.clone() };
                        let name = if at.as_os_str().is_empty() { tr("Folder").to_string() } else { file_name(&at) };
                        let name = truncated(ui, &name, FontId::proportional(13.5), TEXT(), ui.available_width() - 60.0);
                        let name = name.rows.first().map(|r| r.text()).unwrap_or_default();
                        if button(ui, Some(I_FOLDER), &name, !astray(w, n)).on_hover_text(format!("{}\n{}", tr("Put it into another folder"), at.display())).clicked() {
                            let (id, tell, ctx) = (w.id.clone(), self.tell.clone(), ui.ctx().clone());
                            bg::spawn("pick-folder", move || {
                                shell::init_com();
                                if let Some(p) = shell::pick_folder() {
                                    let _ = tell.send((id, p));
                                    ctx.request_repaint();
                                }
                            });
                        }
                    });
                }
            });
        });
    }
}

fn is_torrent(w: &Want, n: &Now) -> bool {
    download::is_torrent(w, n)
}

/// Opens Daleris, in the window that's there where that's wanted.
fn daleris(args: &[&std::ffi::OsStr]) {
    let front: &std::ffi::OsStr = if cfg!(windows) { "--front" } else { "--new-window" }.as_ref();
    let all: Vec<_> = args.iter().copied().chain([front]).collect();
    if let Err(e) = crate::fetch::start_apart(&all) {
        log::error!("Daleris couldn't be opened: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(id: &str, go: Go, state: State) -> (Want, Now) {
        (Want { id: id.into(), url: "https://example.org/a".into(), agent: "x".into(), go, ..Default::default() }, Now { state, file: "/d/a".into(), ..Default::default() })
    }

    fn ids(s: &Shelf) -> Vec<String> {
        s.cards().into_iter().map(|d| d.0.id).collect()
    }

    #[test]
    fn one_that_was_put_away_comes_back_when_its_done() {
        let mut s = Shelf::default();
        let mut of_a_window = one("5", Go::Run, State::Running);
        of_a_window.0.agent.clear();
        s.take(vec![of_a_window, one("4", Go::Run, State::Running), one("3", Go::Run, State::Done), one("1", Go::Run, State::Running)], "2");
        assert_eq!(ids(&s), ["4", "3"], "the browser's, and none from before");
        s.put_away();
        assert!(ids(&s).is_empty() && s.waits());
        s.take(vec![one("4", Go::Run, State::Done), one("3", Go::Run, State::Done)], "2");
        assert_eq!(ids(&s), ["4"]);
        s.put_away();
        s.take(vec![one("4", Go::Run, State::Done)], "2");
        assert!(ids(&s).is_empty() && !s.waits());
    }

    #[test]
    fn only_at_the_end_and_never_too_many() {
        let mut s = Shelf { at_the_end: true, ..Default::default() };
        s.take(vec![one("9", Go::Run, State::Running), one("8", Go::Look, State::Queued), one("7", Go::Run, State::Failed)], "0");
        assert_eq!(ids(&s), ["8", "7"]);
        s.take((1..=9).rev().map(|n| one(&n.to_string(), Go::Run, State::Done)).collect(), "0");
        assert_eq!(ids(&s), ["9", "8"]);
        // on its way to the folder that was chosen
        let mut moves = one("9", Go::Run, State::Done);
        moves.0.folder = "/e".into();
        s.take(vec![moves], "0");
        assert!(ids(&s).is_empty() && s.waits());
    }
}
