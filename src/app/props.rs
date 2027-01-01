//! Our own Properties window: name, type, default app, location, size (folders are
//! measured in the background), dates, attributes, cloud status and drive space.
//! Settings > General can switch back to the Windows dialog.

use super::*;

pub(super) struct PropsState {
    pub generation: u64,
    paths: Vec<PathBuf>,
    entry: Option<Entry>,
    name: String,
    opens_with: Option<String>,
    readonly: bool,
    hidden: bool,
    /// (bytes, files, folders, finished)
    pub size: (u64, usize, usize, bool),
    cancel: Arc<AtomicBool>,
    opened: f64,
    /// where the window first opened (kept so it doesn't follow the main window)
    pos: Option<egui::Pos2>,
}

impl Drop for PropsState {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl App {
    pub(super) fn open_props(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        if paths.len() != 1 {
            return self.show_props(paths, None, None);
        }
        let p = paths[0].clone();
        let look = move || {
            let entry = fsx::stat(&p);
            let opens_with = entry.as_ref().filter(|e| !e.is_dir).and_then(|e| shell::default_app(e.ext()));
            (entry, opens_with)
        };
        self.away(&paths[0].clone(), "props", look, move |app, (entry, opens_with)| app.show_props(paths, entry, opens_with));
    }

    fn show_props(&mut self, paths: Vec<PathBuf>, entry: Option<Entry>, opens_with: Option<String>) {
        let generation = self.preview.generation.wrapping_add(self.props.as_ref().map(|p| p.generation + 1).unwrap_or(1)).wrapping_add(7);
        let cancel = Arc::new(AtomicBool::new(false));
        // measure everything in the background, reporting progress as it goes
        {
            let (tx, ctx, paths, cancel) = (self.tx.clone(), self.ctx.clone(), paths.clone(), cancel.clone());
            let lane = paths[0].clone();
            bg::submit(&lane, "props", move || {
                let (mut bytes, mut files, mut dirs) = (0u64, 0usize, 0usize);
                let mut stack: Vec<PathBuf> = Vec::new();
                for p in &paths {
                    match fsx::stat(p) {
                        Some(e) if e.is_dir && e.attrs & fsx::A_REPARSE == 0 => stack.push(p.clone()),
                        Some(e) if !e.is_dir => {
                            files += 1;
                            bytes += e.size;
                        }
                        _ => {}
                    }
                }
                let mut last = Instant::now();
                while let Some(dir) = stack.pop() {
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    fsx::for_each_raw(&dir, |d| {
                        if d.attrs & fsx::A_DIR != 0 {
                            dirs += 1;
                            if d.attrs & fsx::A_REPARSE == 0 {
                                stack.push(dir.join(d.os_name()));
                            }
                        } else {
                            files += 1;
                            bytes += d.size;
                        }
                    });
                    if last.elapsed() > Duration::from_millis(80) {
                        last = Instant::now();
                        let _ = tx.send(Msg::PropSize { generation, bytes, files, dirs, done: false });
                        ctx.request_repaint();
                    }
                }
                let _ = tx.send(Msg::PropSize { generation, bytes, files, dirs, done: true });
                ctx.request_repaint();
            });
        }
        self.props = Some(PropsState {
            generation,
            name: entry.as_ref().map(|e| e.name.to_string()).unwrap_or_default(),
            readonly: entry.as_ref().is_some_and(|e| e.attrs & fsx::A_READONLY != 0),
            hidden: entry.as_ref().is_some_and(|e| e.attrs & fsx::A_HIDDEN != 0),
            entry,
            opens_with,
            paths,
            size: (0, 0, 0, false),
            cancel,
            opened: self.ctx.input(|i| i.time),
            pos: None,
        });
    }

    /// The Properties window: a real window of its own (own title bar and taskbar entry).
    pub(super) fn props_window(&mut self, ctx: &egui::Context, t: &Tab) {
        let Some(mut p) = self.props.take() else { return };
        let title = match &p.entry {
            Some(e) => trf!("{name} Properties", name = e.name),
            None => trf!("Properties of {n} items", n = fmt_count(p.paths.len())),
        };
        let size = vec2(460.0, 620.0);
        if p.pos.is_none() {
            // centre on the main window the first time
            let main = ctx.input(|i| i.viewport().outer_rect).unwrap_or(ctx.content_rect());
            p.pos = Some(main.center() - size / 2.0);
        }
        let icon = logo_icon();
        let builder = egui::ViewportBuilder::default()
            .with_title(title.clone())
            .with_inner_size(size)
            .with_min_inner_size(vec2(400.0, 420.0))
            .with_position(p.pos.unwrap())
            .with_icon(Arc::new(icon));
        let vid = egui::ViewportId::from_hash_of(("props", p.generation));
        let mut result = PropsResult::Keep;
        if std::env::var("DALERIS_SHOT_PROPS").is_ok() {
            // test hook: the same contents drawn inside the main window so a screenshot can show them
            egui::Window::new(title.clone()).collapsible(false).resizable(false).fixed_size(size - vec2(0.0, 40.0)).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).frame(egui::Frame::window(&ctx.global_style()).fill(BG()).inner_margin(0)).show(ctx, |ui| {
                egui::Panel::bottom("props_footer_t")
                    .frame(egui::Frame::new().fill(by_look(PANEL(), BG())).inner_margin(egui::Margin::symmetric(16, 12)))
                    .show_separator_line(false)
                    .show(ui, |ui| result = result.or(self.props_footer(ui, &p)));
                egui::CentralPanel::default().frame(egui::Frame::new().fill(BG()).inner_margin(egui::Margin::same(16))).show(ui, |ui| {
                    result = result.or(self.props_body(ui, &mut p, t));
                });
            });
            let _ = result; // the test preview never closes
            self.props = Some(p);
            let _ = (vid, builder);
            return;
        }
        ctx.show_viewport_immediate(vid, builder, |vctx, class| {
            if class == egui::ViewportClass::EmbeddedWindow {
                // fallback when separate windows aren't available: egui has already put this in a window of its own
                result = self.props_body(vctx, &mut p, t);
            } else {
                egui::Panel::bottom("props_footer")
                    .frame(egui::Frame::new().fill(by_look(PANEL(), BG())).inner_margin(egui::Margin::symmetric(16, 12)))
                    .show_separator_line(false)
                    .show(vctx, |ui| result = result.or(self.props_footer(ui, &p)));
                egui::CentralPanel::default().frame(egui::Frame::new().fill(BG()).inner_margin(egui::Margin::same(16))).show(vctx, |ui| {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        result = result.or(self.props_body(ui, &mut p, t));
                    });
                });
            }
            if vctx.input(|i| i.viewport().close_requested() || i.key_pressed(Key::Escape)) {
                result = PropsResult::Cancel;
            }
            let fresh = vctx.input(|i| i.time) - p.opened < 0.3;
            if !fresh && vctx.input(|i| i.key_pressed(Key::Enter)) && !vctx.ctx().egui_wants_keyboard_input() {
                result = PropsResult::Ok;
            }
        });
        match result {
            PropsResult::Ok => self.apply_props(&p),
            PropsResult::Apply => {
                self.apply_props(&p);
                self.props = Some(p);
            }
            PropsResult::Cancel => {}
            PropsResult::Keep => self.props = Some(p),
        }
    }

    fn props_footer(&mut self, ui: &mut Ui, p: &PropsState) -> PropsResult {
        let mut r = PropsResult::Keep;
        ui.horizontal(|ui| {
            if shell::HAS_NATIVE_PROPERTIES && !fsx::is_remote(&p.paths[0]) && windows_props_button(ui) {
                self.acts.push(Act::NativeProperties(p.paths[0].clone()));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let btn = |ui: &mut Ui, text: &str, primary: bool| {
                    if own() {
                        return chrome::action_button(ui, text, primary).clicked();
                    }
                    let b = egui::Button::new(egui::RichText::new(text).color(if primary { Color32::WHITE } else { TEXT() }))
                        .min_size(vec2(84.0, 30.0))
                        .corner_radius(R_FIELD())
                        .fill(if primary { ACCENT() } else { RAISED() })
                        .stroke(if primary { Stroke::NONE } else { Stroke::new(1.0_f32, LINE()) });
                    ui.add(b).clicked()
                };
                if btn(ui, tr("Apply"), false) {
                    r = PropsResult::Apply;
                }
                if btn(ui, tr("Cancel"), false) {
                    r = PropsResult::Cancel;
                }
                if btn(ui, tr("OK"), true) {
                    r = PropsResult::Ok;
                }
            });
        });
        r
    }

    fn props_body(&mut self, ui: &mut Ui, p: &mut PropsState, t: &Tab) -> PropsResult {
        let single = p.paths.len() == 1;
        // ---- header: big icon, editable name, type
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::hover());
            match &p.entry {
                Some(e) => {
                    let path = p.paths[0].clone();
                    self.draw_thumb(ui, r, &path, e.ext(), e.is_dir, e.attrs, e.mtime);
                }
                None => {
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, ic(I_COPY), icon_font(34.0), ACCENT());
                }
            }
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.add_space(8.0);
                if single {
                    egui::Frame::new().fill(by_look(RAISED(), FIELD())).stroke(by_look(Stroke::new(1.0_f32, LINE()), Stroke::NONE)).corner_radius(by_look(6, 16)).inner_margin(egui::Margin::symmetric(by_look(8, 14), by_look(5, 6))).show(ui, |ui| {
                        if own() {
                            ui.spacing_mut().interact_size.y = 0.0;
                        }
                        ui.add(egui::TextEdit::singleline(&mut p.name).frame(egui::Frame::NONE).desired_width(ui.available_width()).font(FontId::proportional(15.0)));
                    });
                } else {
                    ui.label(egui::RichText::new(trn!(p.paths.len(), "{n} item", "{n} items")).size(16.0).strong());
                }
                let kind = match &p.entry {
                    Some(e) => self.type_name(e.ext(), e.is_dir),
                    None => tr("Multiple items").into(),
                };
                ui.add_space(2.0);
                ui.label(egui::RichText::new(kind).color(DIM()));
            });
        });
        ui.add_space(14.0);

        let e = p.entry.clone();
        let far = fsx::is_remote(&p.paths[0]);
        // ---- where it is and what opens it
        if let Some(e) = &e {
            prop_card(ui, |ui| {
                if !e.is_dir {
                    prop_row(ui, tr("Opens with"), |ui| {
                        ui.label(p.opens_with.clone().unwrap_or_else(|| tr("Not set").into()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add(egui::Button::new(tr("Change…")).corner_radius(R_BUTTON())).clicked() {
                                self.acts.push(Act::OpenWith(p.paths[0].clone()));
                            }
                        });
                    });
                }
                let loc = fsx::parent_of(&p.paths[0]).map(|d| fsx::readable(&d)).unwrap_or_else(|| fsx::readable(&p.paths[0]));
                prop_row(ui, tr("Location"), |ui| {
                    ui.add(egui::Label::new(&loc).truncate()).on_hover_text(&loc);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let b = ui.add(egui::Button::new("").corner_radius(R_BUTTON()).min_size(vec2(28.0, 24.0)));
                        live::on(&b, || letter(ui.painter(), b.rect.center(), I_COPY, 12.0, TEXT()));
                        if b.on_hover_text(tr("Copy full path")).clicked() {
                            shell::clipboard_set_text(&if far { fsx::readable(&p.paths[0]) } else { p.paths[0].display().to_string() });
                        }
                    });
                });
            });
            ui.add_space(10.0);
        }

        // ---- size
        let (bytes, files, dirs, done) = p.size;
        prop_card(ui, |ui| {
            prop_row(ui, tr("Size"), |ui| {
                ui.label(egui::RichText::new(fmt_size(bytes)).strong());
                ui.label(egui::RichText::new(trn!(bytes, "{n} byte", "{n} bytes")).color(DIM()));
                if !done {
                    ui.add(egui::Spinner::new().size(12.0).color(ACCENT()));
                }
            });
            if e.as_ref().is_none_or(|e| e.is_dir) {
                prop_row(ui, tr("Contains"), |ui| {
                    ui.label(trf!("{files}, {folders}", files = trn!(files, "{n} file", "{n} files"), folders = trn!(dirs, "{n} folder", "{n} folders")));
                });
            }
            // a drive: show its space
            if let Some(d) = p.paths.first().filter(|_| single).and_then(|x| self.drives.iter().find(|d| fsx::same_path(&d.root, x))) {
                if d.ready && d.total > 0 {
                    let used = d.total - d.free;
                    prop_row(ui, tr("Drive"), |ui| {
                        ui.vertical(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
                            ui.painter().rect_filled(r, CornerRadius::same(R_ROW()), TRACK());
                            ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(r.width() * used as f32 / d.total as f32, 8.0)), CornerRadius::same(R_ROW()), ACCENT());
                            ui.label(egui::RichText::new(trf!("{used} used, {free} free of {total}, {fs}", used = fmt_size(used), free = fmt_size(d.free), total = fmt_size(d.total), fs = d.fs)).color(DIM()).size(12.0));
                        });
                    });
                }
            }
        });
        ui.add_space(10.0);

        // ---- dates and status
        if let Some(e) = &e {
            prop_card(ui, |ui| {
                // servers say when something was changed, if at all
                if !far {
                    prop_row(ui, tr("Created"), |ui| {
                        ui.label(fmt_filetime(e.ctime));
                    });
                }
                if !far || e.mtime != 0 {
                    prop_row(ui, tr("Modified"), |ui| {
                        ui.label(fmt_filetime(e.mtime));
                    });
                }
                if e.atime != 0 {
                    prop_row(ui, tr("Accessed"), |ui| {
                        ui.label(fmt_filetime(e.atime));
                    });
                }
                let st = self.cloud_of(&p.paths[0], e.attrs, t);
                if st != Cloud::None {
                    prop_row(ui, tr("Status"), |ui| {
                        ui.label(cloud_text(st));
                    });
                }
            });
            ui.add_space(10.0);
            // ---- attributes, which are this PC's own idea
            if far {
                return PropsResult::Keep;
            }
            prop_card(ui, |ui| {
                prop_row(ui, tr("Attributes"), |ui| {
                    settings_page::toggle(ui, &mut p.readonly, tr("Read-only"));
                    ui.add_space(14.0);
                    settings_page::toggle(ui, &mut p.hidden, tr("Hidden"));
                });
            });
        }
        PropsResult::Keep
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PropsResult {
    Keep,
    Ok,
    Apply,
    Cancel,
}

impl PropsResult {
    /// Keep the first real decision made this frame.
    fn or(self, other: PropsResult) -> PropsResult {
        if self == PropsResult::Keep {
            other
        } else {
            self
        }
    }
}

/// A square button with the Windows logo that opens the Windows Properties dialog.
fn windows_props_button(ui: &mut Ui) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(34.0, 30.0), Sense::click());
    let hot = resp.hovered();
    ui.painter().rect_filled(r, CornerRadius::same(R_PART()), if hot { HOVER() } else { RAISED() });
    ui.painter().rect_stroke(r, CornerRadius::same(R_PART()), Stroke::new(1.0_f32, if hot { ACCENT() } else { LINE() }), StrokeKind::Inside);
    // the four-pane logo
    let col = if hot { ACCENT() } else { DIM() };
    let (s, gap) = (6.0, 1.5);
    let o = r.center() - vec2(s + gap / 2.0, s + gap / 2.0);
    for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        let q = Rect::from_min_size(o + vec2(dx * (s + gap), dy * (s + gap)), vec2(s, s));
        ui.painter().rect_filled(q, CornerRadius::same(1), col);
    }
    resp.on_hover_text(tr("Open the Windows Properties dialog (Security, Details, Previous versions…)")).clicked()
}

/// A rounded group of rows.
fn prop_card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new().fill(PANEL()).stroke(by_look(Stroke::new(1.0_f32, LINE()), Stroke::NONE)).corner_radius(R_CARD()).inner_margin(egui::Margin::symmetric(14, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 2.0;
        add(ui);
    });
}

/// One "label   value" row with an aligned label column.
/// Every row's label, so the column fits the longest in the language shown and the values line up
const ROW_LABELS: [&str; 10] = [tx("Opens with"), tx("Location"), tx("Size"), tx("Contains"), tx("Drive"), tx("Created"), tx("Modified"), tx("Accessed"), tx("Status"), tx("Attributes")];

fn prop_row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let w = ROW_LABELS.iter().map(|l| ui.fonts_mut(|f| f.layout_no_wrap(tr(l).to_string(), font.clone(), DIM()).size().x)).fold(0.0, f32::max) + 12.0;
    let w = w.max(96.0);
    ui.horizontal(|ui| {
        ui.set_min_height(30.0);
        ui.allocate_ui_with_layout(vec2(w, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(w);
            ui.label(egui::RichText::new(label).color(DIM()));
        });
        add(ui);
    });
}

impl App {

    fn apply_props(&mut self, p: &PropsState) {
        let Some(e) = p.entry.clone() else { return };
        let (generation, path, readonly, hidden) = (p.generation, p.paths[0].clone(), p.readonly, p.hidden);
        let new = new_name(&p.name, &e.name);
        let bad = new.as_ref().is_some_and(|n| n.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']));
        if bad {
            self.toast(tr("A file name can't contain any of these characters: \\ / : * ? \" < > |"), true);
        }
        let job = move || {
            let mut path = path;
            let mut wrong = Vec::new();
            let (ro, hid) = (e.attrs & fsx::A_READONLY != 0, e.attrs & fsx::A_HIDDEN != 0);
            if ro != readonly || hid != hidden {
                if let Err(err) = fsx::set_attrs(&path, (ro != readonly).then_some(readonly), (hid != hidden).then_some(hidden)) {
                    wrong.push(trf!("Couldn't change attributes: {err}", err = err));
                }
            }
            if let Some(new) = new.filter(|_| !bad) {
                let dest = path.with_file_name(new);
                match crate::fileops::rename_no_replace(&path, &dest) {
                    Ok(()) => path = dest,
                    Err(err) => wrong.push(trf!("Rename failed: {err}", err = err)),
                }
            }
            (fsx::stat(&path), path, wrong)
        };
        self.away(&p.paths[0], "props", job, move |app, (entry, path, wrong)| {
            for w in wrong {
                app.toast(w, true);
            }
            if let Some(p) = app.props.as_mut().filter(|p| p.generation == generation) {
                p.paths[0] = path;
                p.entry = entry;
            }
            app.reload_servers();
        });
    }
}
