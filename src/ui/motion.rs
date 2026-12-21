//! Phone looks (themes) and motion: springs, ambient colour, press feedback.
//!
//! Springs follow the "response + damping" model Apple's SwiftUI uses: a
//! spring is described by how long it takes to settle (`response`) and how
//! much it bounces (`damping` < 1 overshoots a little). Each spring keeps its
//! position *and velocity* between frames, so a gesture can hand its speed
//! over to the animation and an animation can be grabbed mid-flight.

use std::cell::Cell;
use std::f32::consts::TAU;

use eframe::egui::{self, Color32, Id, Pos2, Rect, Shape, pos2, vec2};

use crate::theme as th;

// ---------- looks ----------

#[derive(Clone, Copy, PartialEq)]
pub struct Look {
    pub name: &'static str,
    pub bg: Color32,
    /// Bottom colour of the page (same as `bg` for a flat page).
    pub bg2: Color32,
    pub card: Color32,
    pub card_hi: Color32,
    pub line: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub dim: Color32,
    pub faint: Color32,
    pub bar: Color32,
    /// A soft glow at the top of pages (alpha 0 = none).
    pub glow: Color32,
    /// Accent for this look (None: the user's accent).
    pub accent: Option<Color32>,
    /// Covers drawn in the theme's colours: tile colour and a dark → light
    /// ramp for the characters (None: the cover's own colours).
    pub tone: Option<(Color32, [Color32; 3])>,
}

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Index of the look that takes its colours from the song playing.
pub const COVER: usize = 1;

// Palettes from well-loved terminal/editor themes (they suit the ASCII
// look): Gruvbox (morhetz), Kanagawa Dragon (rebelot), Everforest (sainnhe),
// plus a warm "vinyl" palette. Flat pages, no gradients.
pub const LOOKS: [Look; 7] = [
    Look {
        name: "Classic",
        bg: th::BG,
        bg2: th::BG,
        card: th::CARD,
        card_hi: th::CARD_HI,
        line: th::LINE,
        text: th::TEXT,
        muted: th::MUTED,
        dim: th::DIM,
        faint: th::FAINT,
        bar: th::BAR,
        glow: Color32::TRANSPARENT,
        accent: None,
        tone: None,
    },
    // filled in from the cover each frame (see `cover_look`)
    Look {
        name: "Cover",
        bg: th::BG,
        bg2: th::BG,
        card: th::CARD,
        card_hi: th::CARD_HI,
        line: th::LINE,
        text: th::TEXT,
        muted: th::MUTED,
        dim: th::DIM,
        faint: th::FAINT,
        bar: th::BAR,
        glow: Color32::TRANSPARENT,
        accent: None,
        tone: None,
    },
    Look {
        name: "Gruvbox",
        bg: hex(0x282828),
        bg2: hex(0x282828),
        card: hex(0x32302f),
        card_hi: hex(0x3c3836),
        line: hex(0x3c3836),
        text: hex(0xebdbb2),
        muted: hex(0xa89984),
        dim: hex(0x7c6f64),
        faint: hex(0x504945),
        bar: hex(0x1d2021),
        glow: Color32::TRANSPARENT,
        accent: Some(hex(0xfe8019)),
        tone: Some((hex(0x1d2021), [hex(0xcc241d), hex(0xd79921), hex(0xebdbb2)])),
    },
    Look {
        name: "Kanagawa",
        bg: hex(0x181616),
        bg2: hex(0x181616),
        card: hex(0x201d1d),
        card_hi: hex(0x2a2727),
        line: hex(0x2a2727),
        text: hex(0xc5c9c5),
        muted: hex(0xa6a69c),
        dim: hex(0x737c73),
        faint: hex(0x393836),
        bar: hex(0x0d0c0c),
        glow: Color32::TRANSPARENT,
        accent: Some(hex(0xc4746e)),
        tone: Some((hex(0x0d0c0c), [hex(0xc4746e), hex(0xc4b28a), hex(0xc5c9c5)])),
    },
    Look {
        name: "Everforest",
        bg: hex(0x2d353b),
        bg2: hex(0x2d353b),
        card: hex(0x343f44),
        card_hi: hex(0x3d484d),
        line: hex(0x3d484d),
        text: hex(0xd3c6aa),
        muted: hex(0x9da9a0),
        dim: hex(0x7a8478),
        faint: hex(0x475258),
        bar: hex(0x232a2e),
        glow: Color32::TRANSPARENT,
        accent: Some(hex(0xa7c080)),
        tone: Some((hex(0x232a2e), [hex(0x83c092), hex(0xa7c080), hex(0xd3c6aa)])),
    },
    Look {
        name: "Vinyl",
        bg: hex(0x1c1917),
        bg2: hex(0x1c1917),
        card: hex(0x2b1d1a),
        card_hi: hex(0x3a2621),
        line: hex(0x33241f),
        text: hex(0xf3e8d4),
        muted: hex(0xbfae96),
        dim: hex(0x8a7a66),
        faint: hex(0x4a3a30),
        bar: hex(0x141110),
        glow: Color32::TRANSPARENT,
        accent: Some(hex(0xd97706)),
        tone: Some((hex(0x120f0d), [hex(0x7c2d12), hex(0xd97706), hex(0xf3e8d4)])),
    },
    Look {
        name: "OLED",
        bg: Color32::BLACK,
        bg2: Color32::BLACK,
        card: hex(0x0e0e0e),
        card_hi: hex(0x1c1c1c),
        line: hex(0x1e1e1e),
        text: th::TEXT,
        muted: th::MUTED,
        dim: th::DIM,
        faint: th::FAINT,
        bar: Color32::BLACK,
        glow: Color32::TRANSPARENT,
        accent: None,
        tone: None,
    },
];

fn hsv(h: f32, s: f32, v: f32) -> Color32 {
    Color32::from(egui::ecolor::HsvaGamma { h, s: s.clamp(0.0, 1.0), v: v.clamp(0.0, 1.0), a: 1.0 })
}

/// The "Cover" look: the whole app takes the colour of the song's cover
/// (`tint`, or None when nothing is playing).
pub fn cover_look(tint: Option<Color32>) -> Look {
    let Some(tint) = tint else { return LOOKS[0] };
    let c = egui::ecolor::HsvaGamma::from(tint);
    let (h, s) = (c.h, c.s);
    let grey = s < 0.12;
    let s2 = if grey { 0.0 } else { s.max(0.35) };
    Look {
        name: "Cover",
        bg: hsv(h, s2 * 0.55, 0.11),
        bg2: hsv(h, s2 * 0.55, 0.07),
        card: hsv(h, s2 * 0.45, 0.16),
        card_hi: hsv(h, s2 * 0.45, 0.22),
        line: hsv(h, s2 * 0.4, 0.2),
        text: hsv(h, s2 * 0.08, 0.97),
        muted: hsv(h, s2 * 0.25, 0.72),
        dim: hsv(h, s2 * 0.25, 0.5),
        faint: hsv(h, s2 * 0.3, 0.3),
        bar: hsv(h, s2 * 0.55, 0.06),
        glow: hsv(h, s2.max(0.3), 0.7),
        accent: if grey { None } else { Some(hsv(h, s.max(0.5), 0.95)) },
        tone: None,
    }
}

thread_local! {
    static CURRENT: Cell<Look> = const { Cell::new(LOOKS[0]) };
    static MOTION: Cell<bool> = const { Cell::new(true) };
}

pub fn set_look(l: Look, motion: bool) {
    CURRENT.with(|c| c.set(l));
    MOTION.with(|m| m.set(motion));
}

/// The phone look in use.
pub fn lk() -> Look {
    CURRENT.with(|c| c.get())
}

pub fn motion_on() -> bool {
    MOTION.with(|m| m.get())
}

/// The accent for this look.
pub fn accent() -> Color32 {
    lk().accent.unwrap_or_else(th::accent)
}

// ---------- springs ----------

#[derive(Clone, Copy, Default)]
struct SpringState {
    x: f32,
    v: f32,
    target: f32,
    init: bool,
}

/// Move toward `target` like a spring and return where it is now.
/// `response` ≈ seconds to settle, `damping` 1.0 = no bounce.
pub fn spring(ctx: &egui::Context, id: Id, target: f32, response: f32, damping: f32) -> f32 {
    let dt = ctx.input(|i| i.stable_dt).clamp(0.0, 1.0 / 20.0);
    let mut s: SpringState = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    if !s.init {
        s = SpringState { x: target, v: 0.0, target, init: true };
    }
    s.target = target;
    if !s.x.is_finite() || !s.v.is_finite() {
        // never let a bad number stick: jump to where it's going
        s.x = target;
        s.v = 0.0;
    }
    let (response, damping) = if motion_on() { (response, damping) } else { (response.min(0.16), 1.0) };
    let w = TAU / response.max(0.01);
    let k = w * w;
    let c = 2.0 * damping * w;
    // a few small steps keep stiff springs stable
    let steps = 4;
    let h = dt / steps as f32;
    for _ in 0..steps {
        let a = -k * (s.x - s.target) - c * s.v;
        s.v += a * h;
        s.x += s.v * h;
    }
    let scale = target.abs().max(1.0);
    if (s.x - s.target).abs() < 0.0005 * scale && s.v.abs() < 0.005 * scale {
        s.x = s.target;
        s.v = 0.0;
    } else {
        ctx.request_repaint();
    }
    ctx.data_mut(|d| d.insert_temp(id, s));
    s.x
}

/// The finger's speed (points/s), always a real number. A tap with no
/// movement on a touchscreen can report an undefined speed.
pub fn finger_speed(ctx: &egui::Context) -> egui::Vec2 {
    let v = ctx.input(|i| i.pointer.velocity());
    let ok = |x: f32| if x.is_finite() { x.clamp(-8000.0, 8000.0) } else { 0.0 };
    egui::vec2(ok(v.x), ok(v.y))
}

/// Put a spring somewhere (a finger is holding it), with a speed.
pub fn spring_set(ctx: &egui::Context, id: Id, x: f32, v: f32) {
    let x = if x.is_finite() { x } else { 0.0 };
    let v = if v.is_finite() { v } else { 0.0 };
    let mut s: SpringState = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    s.x = x;
    s.v = v;
    s.init = true;
    ctx.data_mut(|d| d.insert_temp(id, s));
}

/// 0..1 for how pressed a widget looks (eases in and out).
pub fn press(ui: &egui::Ui, resp: &egui::Response) -> f32 {
    let down = resp.is_pointer_button_down_on();
    spring(ui.ctx(), resp.id.with("press"), if down { 1.0 } else { 0.0 }, 0.22, 0.9).clamp(0.0, 1.2)
}

/// Shrink a rect a little while it's pressed.
pub fn pressed_rect(r: Rect, k: f32) -> Rect {
    if !motion_on() {
        return r;
    }
    let s = 1.0 - 0.04 * k;
    Rect::from_center_size(r.center(), r.size() * s)
}

// ---------- painting ----------

/// A soft round glow: `col` in the middle fading to nothing at `radius`.
pub fn glow(p: &egui::Painter, c: Pos2, radius: f32, col: Color32) {
    if col.a() == 0 || radius < 1.0 {
        return;
    }
    let mut mesh = egui::Mesh::default();
    let n = 48;
    // middle, a half-way ring and the clear edge give a smooth falloff
    mesh.colored_vertex(c, col);
    let mid = col.gamma_multiply(0.45);
    for i in 0..n {
        let a = i as f32 / n as f32 * TAU;
        let d = vec2(a.cos(), a.sin());
        mesh.colored_vertex(c + d * radius * 0.5, mid);
        mesh.colored_vertex(c + d * radius, Color32::TRANSPARENT);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        let (m0, e0, m1, e1) = (1 + 2 * i, 2 + 2 * i, 1 + 2 * j, 2 + 2 * j);
        mesh.add_triangle(0, m0 as u32, m1 as u32);
        mesh.add_triangle(m0 as u32, e0 as u32, e1 as u32);
        mesh.add_triangle(m0 as u32, e1 as u32, m1 as u32);
    }
    p.add(Shape::mesh(mesh));
}

/// A vertical gradient filling `r`.
pub fn vgradient(p: &egui::Painter, r: Rect, top: Color32, bottom: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(r.left_top(), top);
    mesh.colored_vertex(r.right_top(), top);
    mesh.colored_vertex(r.right_bottom(), bottom);
    mesh.colored_vertex(r.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(Shape::mesh(mesh));
}

/// Slowly drifting blobs of colour (the Aurora-style background).
/// `strength` 0..1 scales how bright they are.
pub fn ambient(ctx: &egui::Context, p: &egui::Painter, r: Rect, cols: [Color32; 3], strength: f32) {
    if cols.iter().all(|c| c.a() == 0) || strength <= 0.0 {
        return;
    }
    let t = if motion_on() { ctx.input(|i| i.time) as f32 } else { 0.0 };
    let w = r.width().max(r.height());
    let spots = [
        (0.18, 0.10, 0.75, 0.13, 0.0),
        (0.86, 0.30, 0.65, 0.09, 2.1),
        (0.40, 0.78, 0.80, 0.11, 4.2),
    ];
    for (i, (x, y, size, speed, phase)) in spots.into_iter().enumerate() {
        let col = cols[i];
        if col.a() == 0 {
            continue;
        }
        let dx = (t * speed + phase).sin() * 0.12;
        let dy = (t * speed * 0.8 + phase * 1.3).cos() * 0.08;
        let c = pos2(r.left() + r.width() * (x + dx), r.top() + r.height() * (y + dy));
        let breathe = 1.0 + 0.08 * (t * speed * 1.7 + phase).sin();
        glow(p, c, w * size * 0.62 * breathe, col.gamma_multiply(0.34 * strength));
    }
    if motion_on() {
        // ~30 fps is plenty for something this slow, and easy on the battery
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
    }
}

/// The page background for the current look: flat, or a gentle fade
/// with one soft glow at the top (Cover look).
pub fn page_bg(p: &egui::Painter, r: Rect) {
    let l = lk();
    if l.bg == l.bg2 {
        p.rect_filled(r, egui::CornerRadius::ZERO, l.bg);
    } else {
        vgradient(p, r, l.bg, l.bg2);
    }
    if l.glow.a() > 0 {
        glow(p, pos2(r.center().x, r.top()), r.width() * 0.95, l.glow.gamma_multiply(0.22));
    }
}

/// Lerp two rects (for shared-element transitions).
pub fn lerp_rect(a: Rect, b: Rect, t: f32) -> Rect {
    Rect::from_min_max(a.min + (b.min - a.min) * t, a.max + (b.max - a.max) * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spring_settles_on_target() {
        let ctx = egui::Context::default();
        let id = Id::unique("s");
        spring_set(&ctx, id, 0.0, 0.0);
        let mut x = 0.0;
        for _ in 0..400 {
            let input = egui::RawInput { predicted_dt: 1.0 / 60.0, ..Default::default() };
            let mut out = ctx.run_pass(input, |ctx| {
                x = spring(ctx, id, 1.0, 0.4, 0.8);
            });
            out.textures_delta.clear();
        }
        assert!((x - 1.0).abs() < 0.01, "{x}");
    }
}
