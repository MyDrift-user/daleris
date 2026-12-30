//! Menus one can see through: what's behind a menu is copied from the screen just before it's drawn, blurred, and drawn
//! under it. Only with OpenGL, which the window has wherever there's a driver for the graphics card; elsewhere a menu
//! is solid, as text over text can't be read.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use eframe::egui_glow::{self, CallbackFn};
use eframe::glow::{self, HasContext};

use super::*;

/// How a menu lets through what's behind it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Look {
    /// how solid it is, from 0 to 1
    solid: f32,
    /// how far the blur reaches, in points
    blur: f32,
}

impl Look {
    /// From the two settings, in percent. None for a solid menu.
    fn of(transparency: u16, blur: u16) -> Option<Look> {
        // some of the menu's own colour stays, or its text would be gone over a picture
        (transparency > 0).then(|| Look { solid: 1.0 - 0.9 * f32::from(transparency.min(100)) / 100.0, blur: 0.4 * f32::from(blur.min(100)) })
    }
}

thread_local! {
    static LOOK: Cell<Option<Look>> = const { Cell::new(None) };
    /// whether the window is drawn with OpenGL, and that can do it
    static CAN: Cell<bool> = const { Cell::new(false) };
    static ON_CARD: RefCell<Option<OnCard>> = const { RefCell::new(None) };
}

pub(super) fn allow(gl: bool) {
    CAN.set(gl);
}

pub(super) fn possible() -> bool {
    CAN.get()
}

/// The look for the menus of this frame.
pub(super) fn set(transparency: u16, blur: u16) {
    LOOK.set(Look::of(transparency, blur).filter(|_| possible()));
}

/// A place under a menu that's drawn next on this painter's layer.
pub(super) struct Under {
    painter: egui::Painter,
    /// for the copy, the shadow, and the blurred copy
    at: [egui::layers::ShapeIdx; 3],
    look: Look,
}

pub(super) fn under(painter: egui::Painter) -> Option<Under> {
    let look = LOOK.get()?;
    let at = [(); 3].map(|()| painter.add(egui::Shape::Noop));
    Some(Under { painter, at, look })
}

/// The same under an area of its own, once that has a size: in its very first frame it's measured, and not seen.
pub(super) fn under_area(ctx: &egui::Context, id: egui::Id) -> Option<Under> {
    egui::AreaState::load(ctx, id).and_then(|_| under(layer(ctx, id)))
}

/// The same under a popup, which is measured each time it opens.
fn under_popup(ctx: &egui::Context, id: egui::Id) -> Option<Under> {
    was_there(ctx, id).then(|| under(layer(ctx, id))).flatten()
}

fn layer(ctx: &egui::Context, id: egui::Id) -> egui::Painter {
    ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, id))
}

fn was_there(ctx: &egui::Context, id: egui::Id) -> bool {
    ctx.memory(|m| m.areas().visible_last_frame(&egui::LayerId::new(egui::Order::Foreground, id)))
}

impl Under {
    /// Once it's known where the menu is.
    pub(super) fn lay(self, menu: Rect, corner: impl Into<CornerRadius>) {
        let everywhere = self.painter.clip_rect();
        self.lay_in(menu, corner.into(), everywhere);
    }

    /// The same, with its shadow only in `lit`.
    fn lay_in(self, menu: Rect, corner: CornerRadius, lit: Rect) {
        let ppp = self.painter.ctx().pixels_per_point();
        let (corners, blur) = ([corner.nw, corner.ne, corner.sw, corner.se].map(|c| f32::from(c) * ppp), self.look.blur * ppp);
        let call = |f: Box<dyn Fn(egui::PaintCallbackInfo, &egui_glow::Painter) + Send + Sync>| egui::Shape::Callback(egui::PaintCallback { rect: menu, callback: Arc::new(CallbackFn::new(f)) });
        let [copy, shadow, draw] = self.at;
        // copied before the menu's shadow is there, which would darken it
        self.painter.set(copy, call(Box::new(|info, p| on_card(p.gl(), |c, gl| unsafe { c.copy(gl, &info) }))));
        self.painter.with_clip_rect(lit).set(shadow, self.painter.ctx().global_style().visuals.popup_shadow.as_shape(menu, corner));
        self.painter.set(draw, call(Box::new(move |info, p| on_card(p.gl(), |c, gl| unsafe { c.draw(gl, &info, corners, blur) }))));
    }
}

/// A menu that's one shape with the button it hangs on: of one colour, with one line around both. The button draws its
/// part itself, see `shapes::neck`. Only in Daleris's own look.
pub(super) struct Hung {
    painter: egui::Painter,
    shadow: egui::layers::ShapeIdx,
    under: Option<Under>,
    button: Rect,
    corner: u8,
    /// seen already, not only measured
    seen: bool,
}

impl Hung {
    /// Before anything is drawn on the menu's layer.
    pub fn new(ctx: &egui::Context, layer: egui::Id, button: Rect, corner: u8) -> Hung {
        let painter = self::layer(ctx, layer);
        let shadow = painter.add(egui::Shape::Noop);
        Hung { under: under_area(ctx, layer), painter, shadow, button, corner, seen: egui::AreaState::load(ctx, layer).is_some() }
    }

    /// `f` without what's drawn here. `at_right` is the end of the button it's at, as long as that isn't known.
    pub fn frame(&self, f: egui::Frame, at_right: bool) -> egui::Frame {
        let corners = shapes::Join::of(self.painter.ctx(), self.button, at_right).corners(self.corner);
        thin(f.corner_radius(corners).stroke(Stroke::new(1.0_f32, Color32::TRANSPARENT)).shadow(egui::epaint::Shadow::NONE))
    }

    /// Once it's known where the menu is.
    pub fn end(self, menu: Rect) {
        let ctx = self.painter.ctx();
        let join = shapes::Join::found(ctx, self.button, menu);
        if !self.seen {
            return;
        }
        let corners = join.corners(self.corner);
        // none on the button, which has the menu's colour
        let below = join.beyond(self.painter.clip_rect());
        match self.under {
            Some(u) => u.lay_in(menu, corners, below),
            None => self.painter.with_clip_rect(below).set(self.shadow, ctx.global_style().visuals.popup_shadow.as_shape(menu, corners)),
        }
        self.painter.add(join.outline(self.corner));
        crate::motion::grow_from(ctx, self.painter.layer_id(), menu, Some(join.root()));
    }
}

/// Shows the menu of a button it hangs on.
pub(super) fn show_hung<R>(popup: egui::Popup<'_>, ctx: &egui::Context, button: Rect, add: impl FnOnce(&mut Ui) -> R) {
    show_hung_in(popup, ctx, button, menu_frame(&ctx.global_style()), add);
}

/// The same with a frame of its own.
pub(super) fn show_hung_in<R>(popup: egui::Popup<'_>, ctx: &egui::Context, button: Rect, f: egui::Frame, add: impl FnOnce(&mut Ui) -> R) {
    // in its first frame it's only measured
    let there = popup.is_open() && was_there(ctx, popup.get_id());
    let hung = there.then(|| Hung::new(ctx, popup.get_id(), button, R_MENU()));
    let f = hung.as_ref().map_or(f, |h| h.frame(f, false));
    let shown = popup.gap(shapes::HANG).frame(f).show(|ui| {
        see_through_lines(ui);
        add(ui)
    });
    match (hung, shown) {
        (Some(h), Some(s)) => h.end(s.response.rect),
        // the button has its shape from the next frame on
        (None, Some(s)) => _ = shapes::Join::found(ctx, button, s.response.rect),
        _ => {}
    }
}

/// Lines of the menu light up so that what's behind shows through there too.
fn see_through_lines(ui: &mut Ui) {
    if LOOK.get().is_some() {
        let v = ui.visuals_mut();
        for w in [&mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.weak_bg_fill = hover();
        }
    }
}

/// The fill and line of a button in Explorer's look while its menu is open, where menus are glass: the same as theirs.
/// None where it has its usual look. In Daleris's own look the two are one shape anyway, see `Hung`.
pub(super) fn open_look() -> Option<(Color32, Stroke)> {
    (LOOK.get().is_some() && !own()).then(|| (fill(), Stroke::new(1.0_f32, LINE())))
}

/// A button of egui's with that, `open` while its menu is.
pub(super) fn button(ui: &mut Ui, open: bool, b: egui::Button<'_>) -> Response {
    let Some((fill, line)) = open_look().filter(|_| open) else { return ui.add(b) };
    let below = ui.painter().add(egui::Shape::Noop);
    let r = ui.add(b.fill(Color32::TRANSPARENT).stroke(Stroke::NONE));
    ui.painter().set(below, egui::epaint::RectShape::new(r.rect, CornerRadius::same(R_BUTTON()), fill, line, StrokeKind::Inside));
    r
}

/// What a menu is filled with.
pub(super) fn fill() -> Color32 {
    thin(egui::Frame::new().fill(RAISED())).fill
}

/// The frame of a menu: solid, or with `under` below it.
pub(super) fn frame(style: &egui::Style) -> egui::Frame {
    thin(menu_frame(style))
}

pub(super) fn menu_frame(style: &egui::Style) -> egui::Frame {
    let f = egui::Frame::menu(style);
    if own() { f.inner_margin(4).corner_radius(R_MENU()) } else { f }
}

/// The same for the frame of anything else that opens over the window.
pub(super) fn thin(f: egui::Frame) -> egui::Frame {
    match LOOK.get() {
        Some(l) => f.fill(f.fill.gamma_multiply(l.solid)).shadow(egui::epaint::Shadow::NONE),
        None => f,
    }
}

/// What lights up under the pointer in a menu: with a solid one the usual colour, else as much of the text's colour as
/// makes that of it, so that what's behind shows through here too.
pub(super) fn hover() -> Color32 {
    if LOOK.get().is_none() { HOVER() } else { veil(RAISED(), HOVER(), TEXT()) }
}

fn veil(under: Color32, wanted: Color32, with: Color32) -> Color32 {
    let from = |c: Color32| f32::from(c.g()) - f32::from(under.g());
    // a little is always seen, also over a picture
    with.gamma_multiply((from(wanted) / from(with)).clamp(0.08, 0.3))
}

/// Shows a menu of egui's with that look.
pub(super) fn show<R>(popup: egui::Popup<'_>, ctx: &egui::Context, add: impl FnOnce(&mut Ui) -> R) -> Option<egui::InnerResponse<R>> {
    show_in(popup, ctx, menu_frame(&ctx.global_style()), add)
}

/// The same with a frame of its own, such as one with more room in it.
pub(super) fn show_in<R>(popup: egui::Popup<'_>, ctx: &egui::Context, f: egui::Frame, add: impl FnOnce(&mut Ui) -> R) -> Option<egui::InnerResponse<R>> {
    let under = popup.is_open().then(|| under_popup(ctx, popup.get_id())).flatten();
    let shown = popup.frame(thin(f)).show(|ui| {
        see_through_lines(ui);
        add(ui)
    });
    if let Some(s) = &shown {
        if let Some(u) = under {
            u.lay(s.response.rect, CornerRadius::same(R_MENU()));
        }
        crate::motion::grow(ctx, s.response.layer_id, s.response.rect);
    }
    shown
}

/// The menu beside a line of one of egui's.
pub(super) fn submenu(ui: &mut Ui, line: &Response, add: impl FnOnce(&mut Ui)) {
    use egui::containers::menu::SubMenu;
    let ctx = ui.ctx().clone();
    let under = under_popup(&ctx, SubMenu::id_from_widget_id(line.id));
    // it takes its frame from the menu's style
    let f = frame(&ctx.global_style());
    let style = egui::style::StyleModifier::new(move |s| {
        (s.visuals.window_fill, s.visuals.popup_shadow) = (f.fill, f.shadow);
        (s.visuals.menu_corner_radius, s.spacing.menu_margin) = (f.corner_radius, f.inner_margin);
    });
    let shown = SubMenu::new().config(egui::containers::menu::MenuConfig::new().style(style)).show(ui, line, add);
    if let Some(s) = shown {
        if let Some(u) = under {
            u.lay(s.response.rect, CornerRadius::same(R_MENU()));
        }
        crate::motion::grow(&ctx, s.response.layer_id, s.response.rect);
    }
}

/// The right-click menu of something that isn't a file.
pub(super) fn context_menu(resp: &Response, add: impl FnOnce(&mut Ui)) {
    show(egui::Popup::context_menu(resp), &resp.ctx, add);
}

/// Light along the edge of a box in a window one can see through, where its fill alone hardly stands out: brighter at
/// the top, as if it came from there.
pub(super) fn rim(p: &egui::Painter, r: Rect, corner: impl Into<CornerRadius>) {
    if !crate::theme::is_see_through() {
        return;
    }
    let corner = corner.into();
    let white = |dark, light| Color32::from_white_alpha(if pal().dark { dark } else { light });
    p.rect_stroke(r, corner, Stroke::new(1.0_f32, white(0x16, 0x50)), StrokeKind::Inside);
    let top = r.with_max_y(r.top() + f32::from(corner.nw).min(r.height() / 2.0));
    p.with_clip_rect(p.clip_rect().intersect(top)).rect_stroke(r, corner, Stroke::new(1.0_f32, white(0x1c, 0x60)), StrokeKind::Inside);
}

/// What's kept on the graphics card.
struct OnCard {
    program: glow::Program,
    vertices: glow::VertexArray,
    texture: glow::Texture,
}

/// Makes it the first time. Where that fails, menus are solid from then on.
fn on_card(gl: &Arc<glow::Context>, then: impl FnOnce(&OnCard, &glow::Context)) {
    ON_CARD.with_borrow_mut(|c| {
        if c.is_none() && possible() {
            match unsafe { OnCard::new(gl) } {
                Ok(made) => *c = Some(made),
                Err(e) => {
                    log::warn!("menus can't be seen through: {e}");
                    allow(false);
                }
            }
        }
        if let Some(c) = c {
            then(c, gl);
        }
    });
}

const VERTEX: &str = r"// i18n-ignore: code for the graphics card
out vec2 v_uv;
void main() {
    v_uv = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);
    gl_Position = vec4(v_uv * 2.0 - 1.0, 0.0, 1.0);
}";

/// The blur takes 81 samples from a copy that's as much smaller as they're apart, so none is left out between them.
const FRAGMENT: &str = r"// i18n-ignore: code for the graphics card
precision highp float;
uniform sampler2D u_behind;
uniform vec2 u_size;
// at the top left, the top right, the bottom left and the bottom right
uniform vec4 u_corner;
uniform float u_blur;
uniform bool u_clear;
in vec2 v_uv;
out vec4 o_colour;
void main() {
    vec2 ends = v_uv.y > 0.5 ? u_corner.xy : u_corner.zw;
    float corner = v_uv.x < 0.5 ? ends.x : ends.y;
    vec2 out_by = abs(v_uv * u_size - u_size * 0.5) - (u_size * 0.5 - corner);
    float inside = clamp(corner - length(max(out_by, 0.0)) - min(max(out_by.x, out_by.y), 0.0) + 0.5, 0.0, 1.0);
    if (u_clear) {
        o_colour = vec4(inside);
        return;
    }
    vec4 sum = vec4(0.0);
    float all = 0.0;
    if (u_blur < 0.5) {
        sum = textureLod(u_behind, v_uv, 0.0);
        all = 1.0;
    } else {
        float level = max(log2(u_blur / 4.0), 0.0);
        for (int x = -4; x <= 4; x++) {
            for (int y = -4; y <= 4; y++) {
                vec2 by = vec2(float(x), float(y)) / 4.0;
                float weight = exp(-2.0 * dot(by, by));
                sum += weight * textureLod(u_behind, v_uv + by * u_blur / u_size, level);
                all += weight;
            }
        }
    }
    o_colour = sum / all * inside;
}";

impl OnCard {
    unsafe fn new(gl: &glow::Context) -> Result<OnCard, String> { unsafe {
        let version = egui_glow::ShaderVersion::get(gl);
        if !version.is_new_shader_interface() {
            return Err("this OpenGL is too old".into()); // i18n-ignore: log
        }
        let program = gl.create_program()?;
        for (kind, text) in [(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, FRAGMENT)] {
            let s = gl.create_shader(kind)?;
            gl.shader_source(s, &format!("{}\n{text}", version.version_declaration()));
            gl.compile_shader(s);
            if !gl.get_shader_compile_status(s) {
                return Err(gl.get_shader_info_log(s));
            }
            gl.attach_shader(program, s);
            gl.delete_shader(s);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        Ok(OnCard { program, vertices: gl.create_vertex_array()?, texture: gl.create_texture()? })
    }}

    /// What's on the screen where the menu goes.
    unsafe fn copy(&self, gl: &glow::Context, info: &egui::PaintCallbackInfo) { unsafe {
        let v = info.viewport_in_pixels();
        if v.width_px < 1 || v.height_px < 1 {
            return;
        }
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(self.texture));
        while gl.get_error() != glow::NO_ERROR {}
        gl.copy_tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8, v.left_px, v.from_bottom_px, v.width_px, v.height_px, 0);
        // a window without transparency of its own has no such part to copy from
        if gl.get_error() != glow::NO_ERROR {
            gl.copy_tex_image_2d(glow::TEXTURE_2D, 0, glow::RGB8, v.left_px, v.from_bottom_px, v.width_px, v.height_px, 0);
        }
        gl.generate_mipmap(glow::TEXTURE_2D);
        for (what, how) in [(glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR), (glow::TEXTURE_MAG_FILTER, glow::LINEAR), (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE), (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE)] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, what, how as i32);
        }
        gl.bind_texture(glow::TEXTURE_2D, None);
    }}

    unsafe fn draw(&self, gl: &glow::Context, info: &egui::PaintCallbackInfo, corners: [f32; 4], blur: f32) { unsafe {
        let v = info.viewport_in_pixels();
        gl.use_program(Some(self.program));
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(self.texture));
        let at = |name: &str| gl.get_uniform_location(self.program, name);
        gl.uniform_1_i32(at("u_behind").as_ref(), 0);
        gl.uniform_2_f32(at("u_size").as_ref(), v.width_px as f32, v.height_px as f32);
        gl.uniform_4_f32_slice(at("u_corner").as_ref(), &corners);
        gl.uniform_1_f32(at("u_blur").as_ref(), blur);
        gl.enable(glow::BLEND);
        gl.blend_equation(glow::FUNC_ADD);
        gl.bind_vertex_array(Some(self.vertices));
        // in place of what's there, not over it: a window one can see through would be half as clear below a menu
        for (clear, from, to) in [(1, glow::ZERO, glow::ONE_MINUS_SRC_ALPHA), (0, glow::ONE, glow::ONE)] {
            gl.uniform_1_i32(at("u_clear").as_ref(), clear);
            gl.blend_func(from, to);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
        }
        gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
        gl.bind_vertex_array(None);
        gl.bind_texture(glow::TEXTURE_2D, None);
    }}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_lights_up_lets_through_and_looks_as_usual_on_a_solid_menu() {
        let g = Color32::from_gray;
        for (menu, hover, text) in [(250, 235, 20), (40, 58, 240)] {
            let v = veil(g(menu), g(hover), g(text));
            let on_menu = f32::from(v.g()) + f32::from(menu) * (1.0 - f32::from(v.a()) / 255.0);
            assert!(v.a() < 80 && (on_menu - f32::from(hover)).abs() < 6.0, "{on_menu} for {hover}");
        }
    }

    #[test]
    fn an_open_button_is_as_clear_as_its_menu_only_in_explorers_look() {
        use crate::theme::{ACCENTS, Palette, apply};
        let ctx = egui::Context::default();
        allow(true);
        apply(&ctx, Palette::explorer(false, ACCENTS[0].1));
        set(65, 75);
        assert_eq!(open_look().unwrap().0, frame(&ctx.global_style()).fill);
        set(0, 75);
        assert!(open_look().is_none(), "solid menus leave it as it was");
        set(65, 75);
        apply(&ctx, Palette::new(true, ACCENTS[0].1));
        assert!(open_look().is_none(), "there it's one shape with its menu");
    }

    #[test]
    fn a_menu_is_solid_at_none_and_never_quite_gone() {
        assert_eq!(Look::of(0, 100), None);
        assert_eq!(Look::of(100, 0), Look::of(900, 0), "no more than all of it");
        assert!((Look::of(100, 0).unwrap().solid - 0.1).abs() < 1e-6);
        assert_eq!(Look::of(50, 50).unwrap().blur, 20.0);
    }
}
