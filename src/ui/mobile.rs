//! The phone layout (used by the Android app).
//!
//! Same app and data as desktop, laid out the way phone music apps are:
//! a tab bar at the bottom (Home, Search, Library, Settings), a mini player
//! above it, a full-screen player that slides up, action sheets instead of
//! right-click menus, and big touch targets everywhere. The ASCII covers and
//! mono labels stay, so it still looks like tunebox.
//!
//! On desktop, `TUNEBOX_MOBILE=1` shows this layout too (for testing).

use super::*;
use crate::SearchView;
use super::motion::{self, accent, lk, spring, spring_set};

/// Page margin.
const M: f32 = 20.0;
const TAB_H: f32 = 62.0;
const MINI_H: f32 = 64.0;
const ROW_H: f32 = 68.0;

/// Use the phone layout?
pub fn wanted() -> bool {
    cfg!(target_os = "android") || std::env::var_os("TUNEBOX_MOBILE").is_some()
}

/// Space taken by the status bar, the navigation bar and the keyboard, in
/// points: (top, bottom, keyboard).
fn insets(ctx: &egui::Context) -> (f32, f32, f32) {
    #[cfg(target_os = "android")]
    {
        let ppp = ctx.pixels_per_point().max(0.5);
        let (t, b, k) = crate::android::insets_px();
        (t / ppp, b / ppp, k / ppp)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = ctx;
        let env = |k: &str, d: f32| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
        (env("TUNEBOX_INSET_TOP", 0.0), env("TUNEBOX_INSET_BOTTOM", 0.0), 0.0)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Home,
    Search,
    Library,
    Settings,
}

fn tab_of(v: &View) -> Tab {
    match v {
        View::Home | View::List(..) => Tab::Home,
        View::Search(_) | View::Album(_) => Tab::Search,
        View::Liked | View::Downloads | View::History | View::Import => Tab::Library,
        View::Settings => Tab::Settings,
    }
}

fn empty_search() -> View {
    View::Search(SearchView { query: String::new(), req: 0, loading: false, songs: vec![], albums: vec![], albums_loading: false, tab: SearchTab::Songs })
}

/// A song's actions, shown as a sheet from the bottom.
#[derive(Clone)]
struct Sheet {
    track: Track,
    idx: usize,
    /// 0 normal, 1 downloads, 2 queue
    kind: u8,
}

fn sheet_id() -> Id {
    Id::unique("m-sheet")
}
fn panel_id() -> Id {
    Id::unique("m-np-panel")
}

fn open_sheet(ui: &Ui, s: Sheet) {
    ui.ctx().data_mut(|d| d.insert_temp(sheet_id(), Some(s)));
}

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

// ---------- the whole screen ----------

fn np_spring() -> Id {
    Id::unique("m-np-spring")
}
/// How far a finger has dragged the player (px; None = not dragging).
fn np_drag_id() -> Id {
    Id::unique("m-np-drag")
}
/// Where the mini player's cover was last frame (for the cover flying up).
fn mini_cov_id() -> Id {
    Id::unique("m-mini-cov")
}
/// Where Home's logo sits (where the intro logo lands).
fn kicker_id() -> Id {
    Id::unique("m-kicker")
}

const INTRO_HOLD: f32 = 0.55;
const INTRO_FLY: f32 = 0.9;

thread_local! {
    /// Seconds into the opening animation, counted in frames actually drawn
    /// (None before the first frame).
    static INTRO_T: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
}

/// Move the opening animation on by one frame. A slow frame (the app still
/// settling in) only moves it a little, so it's never skipped.
fn tick_intro(ctx: &egui::Context) {
    let dt = ctx.input(|i| i.stable_dt).min(1.0 / 45.0);
    INTRO_T.with(|c| c.set(Some(c.get().map(|t| t + dt).unwrap_or(0.0))));
}

/// 0..1 through the opening animation (None once it's over).
fn intro(_app: &App) -> Option<f32> {
    if !motion::motion_on() {
        return None;
    }
    // TUNEBOX_INTRO_AT=0.5 freezes the opening half-way (for screenshots)
    if let Some(v) = std::env::var("TUNEBOX_INTRO_AT").ok().and_then(|v| v.parse::<f32>().ok()) {
        return Some(v);
    }
    let t = INTRO_T.with(|c| c.get()).unwrap_or(0.0);
    let u = (t - INTRO_HOLD) / INTRO_FLY;
    if u >= 1.0 { None } else { Some(u.max(0.0)) }
}

/// Overshoots a touch, then settles (like a lightly damped spring).
fn ease_back(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let s = 1.25;
    let u = t - 1.0;
    1.0 + (s + 1.0) * u * u * u + s * u * u
}

fn logo_big(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let id = Id::unique("m-logo-big");
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(t);
    }
    let img = image::load_from_memory(include_bytes!("../../assets/icon/mark-512.png")).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let tex = ctx.load_texture("logo-big", egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()), egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    Some(tex)
}

/// The colour of the cover playing now.
fn now_tint(app: &App) -> Option<Color32> {
    let t = app.now.as_ref()?;
    let c = app.art.get(&t.id, || t.cover_url());
    Some(match &c {
        Some(c) => c.tile_colour(),
        None => th::palette_for(&t.id).bg,
    })
}

/// The tile colour behind an ASCII cover in the current theme.
fn cover_bg(app: &App, id: &str, cover: Option<&art::Cover>) -> Color32 {
    match art::tone().and(lk().tone) {
        Some((bg, _)) => bg,
        None => match cover {
            Some(c) if art::full_colour() => c.tile_colour(),
            _ => {
                let _ = app;
                th::palette_for(id).bg
            }
        },
    }
}

/// A little vibration (phone only, if turned on).
pub fn buzz(app: &App, kind: &str) {
    if app.settings.haptics {
        #[cfg(target_os = "android")]
        crate::android::haptic(kind);
    }
    let _ = kind;
}

// ---------- the whole screen ----------

pub fn draw(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    PAD_V.with(|p| p.set(M));
    let look = if app.settings.mobile_theme == motion::COVER {
        // follow the song's colour, easing from one cover to the next
        let tint = now_tint(app).map(|c| {
            let ch = |i: usize, v: u8| spring(&ctx, Id::unique(("m-cover-tint", i)), v as f32, 0.9, 1.0).clamp(0.0, 255.0) as u8;
            Color32::from_rgb(ch(0, c.r()), ch(1, c.g()), ch(2, c.b()))
        });
        motion::cover_look(tint)
    } else {
        motion::LOOKS[app.settings.mobile_theme.min(motion::LOOKS.len() - 1)]
    };
    motion::set_look(look, app.settings.motion);
    tick_intro(&ctx);
    art::set_tone(if app.settings.theme_covers { look.tone.map(|t| t.1) } else { None });

    // Back button: close what's on top first.
    let sheet: Option<Sheet> = ctx.data(|d| d.get_temp::<Option<Sheet>>(sheet_id()).flatten());
    let panel_open: bool = ctx.data(|d| d.get_temp(panel_id()).unwrap_or(false));
    if sheet.is_some() || (panel_open && app.now_view) {
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::BrowserBack)) {
            if sheet.is_some() {
                ctx.data_mut(|d| d.insert_temp::<Option<Sheet>>(sheet_id(), None));
            } else {
                ctx.data_mut(|d| d.insert_temp(panel_id(), false));
            }
        }
    }
    keyboard(app, ui);
    // the lyrics / up next panel belongs to one visit of the player
    if !app.now_view && panel_open {
        ctx.data_mut(|d| d.insert_temp(panel_id(), false));
    }

    let full = ui.max_rect();
    let (top, bottom, kb) = insets(&ctx);
    motion::page_bg(ui.painter(), full);
    let kb_open = kb > 60.0;
    let show_mini = app.now.is_some() && !kb_open;
    let tab_h = if kb_open { 0.0 } else { TAB_H + bottom };
    let content_bottom = full.bottom() - if kb_open { kb } else { tab_h + if show_mini { MINI_H + 12.0 } else { 0.0 } };
    let content = Rect::from_min_max(pos2(full.left(), full.top() + top), pos2(full.right(), content_bottom.max(full.top() + top + 80.0)));

    page(app, ui, content);
    if show_mini {
        let r = Rect::from_min_size(pos2(full.left() + 8.0, content.bottom() + 4.0), vec2(full.width() - 16.0, MINI_H));
        mini_player(app, ui, r, full.height());
    } else {
        ctx.data_mut(|d| d.remove::<Rect>(mini_cov_id()));
    }
    if !kb_open {
        tab_bar(app, ui, Rect::from_min_max(pos2(full.left(), full.bottom() - tab_h), full.max), bottom);
    }
    // toasts sit above the mini player, or at the bottom of the player
    let toast_at = if app.now_view { Rect::from_min_max(full.min, pos2(full.right(), full.bottom() - bottom - 8.0)) } else { content };
    toast(app, ui, toast_at);

    // The full-screen player rides on a spring: 0 = open, 1 = hidden.
    // A finger can hold it anywhere; letting go hands the finger's speed
    // to the spring, so it keeps moving the way it was thrown.
    if app.now.is_none() {
        app.now_view = false;
    }
    let drag: Option<f32> = ctx.data(|d| d.get_temp::<Option<f32>>(np_drag_id()).flatten());
    let h = match drag {
        Some(px) => {
            let x = px / full.height();
            let x = x.clamp(0.0, 1.0);
            spring_set(&ctx, np_spring(), x, 0.0);
            x
        }
        None => spring(&ctx, np_spring(), if app.now_view { 0.0 } else { 1.0 }, 0.46, 0.84),
    };
    if h < 0.999 && app.now.is_some() {
        // dim what's behind as the player comes up
        let k = (1.0 - h).clamp(0.0, 1.0);
        ui.painter().rect_filled(full, CornerRadius::ZERO, Color32::from_black_alpha((k * 150.0) as u8));
        let r = full.translate(vec2(0.0, h.max(-0.2) * full.height()));
        // drawn last in the same layer, so it sits on top and takes the taps
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::top_down(egui::Align::Min)));
        child.set_clip_rect(full);
        now_playing_m(app, &mut child, r, top, bottom, h, full.height());
    }
    if let Some(s) = sheet {
        action_sheet(app, ui, full, bottom, s);
    }
    picker_sheet(app, ui, full, bottom);
    intro_overlay(app, ui, full);
}

/// The opening: the logo from the splash screen flies to its place at the
/// top of Home while the app fades in underneath.
fn intro_overlay(app: &App, ui: &Ui, full: Rect) {
    let Some(u) = intro(app) else { return };
    let ctx = ui.ctx();
    ctx.request_repaint();
    let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("m-intro")));
    let fly = ease_back(u);
    // the splash colour fades away as the logo leaves
    let bg_a = (1.0 - ((u - 0.1) / 0.6).clamp(0.0, 1.0)).powf(1.4);
    p.rect_filled(full, CornerRadius::ZERO, th::BG.gamma_multiply(bg_a));
    let start = Rect::from_center_size(full.center(), vec2(160.0, 160.0));
    let end: Rect = ctx
        .data(|d| d.get_temp(kicker_id()))
        .unwrap_or_else(|| Rect::from_min_size(pos2(full.left() + M, full.top() + 40.0), vec2(22.0, 22.0)));
    // the path bends a little, like a thrown object
    let mut r = motion::lerp_rect(start, end, fly);
    let arc = (fly.clamp(0.0, 1.0) * std::f32::consts::PI).sin() * 28.0;
    r = r.translate(vec2(arc * 0.4, -arc));
    if let Some(tex) = logo_big(ctx) {
        // the glow comes up softly behind the logo (lights coming on), then
        // fades as the logo flies off
        let t = INTRO_T.with(|c| c.get()).unwrap_or(0.0);
        let on = {
            let x = (t / (INTRO_HOLD * 0.9)).clamp(0.0, 1.0);
            x * x * (3.0 - 2.0 * x)
        };
        let glow_a = on * (1.0 - u).clamp(0.0, 1.0).powf(1.5);
        motion::glow(&p, r.center(), r.width() * 1.1, accent().gamma_multiply(0.35 * glow_a));
        p.image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }
}

// ---------- tab bar, mini player, toast ----------

fn tab_bar(app: &mut App, ui: &mut Ui, r: Rect, bottom: f32) {
    let p = ui.painter().clone();
    p.rect_filled(r, CornerRadius::ZERO, lk().bar);
    p.line_segment([r.left_top(), r.right_top()], Stroke::new(1.0, lk().line));
    let current = tab_of(&app.view);
    let tabs = [(Tab::Home, Nav::Home, "Home"), (Tab::Search, Nav::Search, "Search"), (Tab::Library, Nav::Liked, "Library"), (Tab::Settings, Nav::Settings, "Settings")];
    let w = r.width() / tabs.len() as f32;
    for (i, (tab, icon, name)) in tabs.into_iter().enumerate() {
        let cell = Rect::from_min_size(pos2(r.left() + i as f32 * w, r.top()), vec2(w, r.height() - bottom));
        let resp = click(ui, cell, ("m-tab", i));
        let active = current == tab;
        let col = if active { lk().text } else { lk().muted };
        nav_icon(&p, pos2(cell.center().x, cell.top() + 22.0), icon, col);
        text(&p, pos2(cell.center().x, cell.top() + 40.0), Align2::CENTER_TOP, name, f(11.0, if active { Fam::Medium } else { Fam::Body }), col, 0.0, None);
        if active {
            // the little bar slides over to the tab you picked
            let x = spring(ui.ctx(), Id::unique("m-tab-ind"), cell.center().x, 0.38, 0.78);
            let stretch = (x - cell.center().x).abs().min(40.0) * 0.5;
            p.rect_filled(Rect::from_center_size(pos2(x, cell.top() + 2.0), vec2(22.0 + stretch, 3.0)), CornerRadius::same(2), accent());
        }
        if resp.clicked() {
            if !active {
                buzz(app, "tick");
            }
            app.now_view = false;
            match tab {
                Tab::Home => {
                    if !matches!(app.view, View::Home) {
                        app.go(View::Home);
                    }
                }
                Tab::Search => {
                    if !matches!(app.view, View::Search(_)) {
                        app.go(empty_search());
                    } else if active {
                        app.focus_search = true;
                    }
                }
                Tab::Library => {
                    if !matches!(app.view, View::Liked | View::Downloads | View::History) {
                        app.go(View::Liked);
                    }
                }
                Tab::Settings => {
                    if !matches!(app.view, View::Settings) {
                        app.go(View::Settings);
                    }
                }
            }
        }
    }
}

fn mini_player(app: &mut App, ui: &mut Ui, r: Rect, screen_h: f32) {
    let Some(t) = app.now.clone() else { return };
    let p = ui.painter().clone();
    let pal = th::palette_for(&t.id);
    let bg = pal.bg.lerp_to_gamma(lk().bg, 0.45);
    p.rect_filled(r, CornerRadius::same(14), bg);
    p.rect_filled(r, CornerRadius::same(14), lk().card);

    let resp = ui.interact(r, ui.scope_id().with("m-mini"), Sense::click_and_drag());
    // drag up: the player follows the finger
    if resp.dragged() && !app.now_view {
        let ctx = ui.ctx();
        let cur: f32 = ctx.data(|d| d.get_temp::<Option<f32>>(np_drag_id()).flatten()).unwrap_or(screen_h);
        ctx.data_mut(|d| d.insert_temp(np_drag_id(), Some((cur + resp.drag_delta().y).clamp(0.0, screen_h))));
    }
    if resp.drag_stopped() && !app.now_view {
        release_np(app, &ui.ctx().clone(), screen_h, false);
    }

    let cov = Rect::from_min_size(r.min + vec2(10.0, 10.0), vec2(r.height() - 20.0, r.height() - 20.0));
    ui.ctx().data_mut(|d| d.insert_temp(mini_cov_id(), cov));
    rcover(app, &p, cov, &t.id, || t.cover_url(), 8);
    let play_c = pos2(r.right() - 30.0, r.center().y);
    let like_c = pos2(r.right() - 76.0, r.center().y);
    let tx = cov.right() + 12.0;
    let tw = like_c.x - 26.0 - tx;
    text(&p, pos2(tx, r.center().y - 1.0), Align2::LEFT_BOTTOM, &t.title, f(14.5, Fam::Medium), lk().text, 0.0, Some(tw));
    let sub = if app.state == State::Loading || app.resuming.is_some() { "loading…".to_string() } else { t.artist.clone() };
    text(&p, pos2(tx, r.center().y + 2.0), Align2::LEFT_TOP, &sub, f(12.5, Fam::Body), lk().muted, 0.0, Some(tw));

    let liked = app.lib.is_liked(&t.id);
    let lresp = click(ui, Rect::from_center_size(like_c, vec2(44.0, 44.0)), "m-mini-like");
    heart(&p, like_c, liked, if liked { song_accent(app) } else { lk().text });
    if lresp.clicked() {
        app.toggle_like(&t);
    }
    let presp = click(ui, Rect::from_center_size(play_c, vec2(48.0, 48.0)), "m-mini-play");
    play_glyph(app, &p, play_c, 20.0, lk().text);
    if presp.clicked() {
        app.toggle_pause();
    }

    // progress along the bottom edge
    if let Some(d) = app.duration {
        let frac = (app.position().as_secs_f32() / d.as_secs_f32().max(1.0)).clamp(0.0, 1.0);
        let line = Rect::from_min_size(pos2(r.left() + 12.0, r.bottom() - 3.0), vec2(r.width() - 24.0, 2.0));
        p.rect_filled(line, CornerRadius::same(1), Color32::from_white_alpha(28));
        p.rect_filled(Rect::from_min_size(line.min, vec2(line.width() * frac, 2.0)), CornerRadius::same(1), song_accent(app));
    }
    if resp.clicked() && !lresp.clicked() && !presp.clicked() {
        let pos = resp.interact_pointer_pos().unwrap_or(r.center());
        if pos.x < like_c.x - 24.0 {
            app.now_view = true;
        }
    }
}

fn toast(app: &App, ui: &Ui, content: Rect) {
    if app.status.is_empty() || app.status_at.elapsed() > Duration::from_secs(5) {
        return;
    }
    let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("m-toast")));
    let w = content.width() - 2.0 * M;
    let g = th::layout_wrap(&p, &app.status, f(13.0, Fam::Body), lk().text, 0.0, w - 28.0, 3, None);
    let h = g.size().y + 22.0;
    let r = Rect::from_min_size(pos2(content.left() + M, content.bottom() - h - 10.0), vec2(w, h));
    let fade = (1.0 - (app.status_at.elapsed().as_secs_f32() - 4.4).max(0.0) / 0.6).clamp(0.0, 1.0);
    p.rect_filled(r, CornerRadius::same(12), lk().card_hi.gamma_multiply(fade));
    p.galley(r.min + vec2(14.0, 11.0), g, lk().text.gamma_multiply(fade));
    ui.ctx().request_repaint_after(Duration::from_millis(200));
}

// ---------- small pieces ----------

/// An ASCII cover with rounded corners.
fn rcover(app: &App, painter: &egui::Painter, rect: Rect, id: &str, url: impl FnOnce() -> String, radius: u8) {
    let pal = th::palette_for(id);
    let c = app.art.get(id, url);
    let bg = cover_bg(app, id, c.as_deref());
    painter.rect_filled(rect, CornerRadius::same(radius), bg);
    let cols = if rect.width() < 100.0 { (rect.width() / 4.0) as usize } else { (rect.width() / 6.4) as usize }.clamp(9, 48);
    art::paint(painter, rect.shrink(rect.width() * 0.08), c.as_deref(), art::hash(id), cols, pal.ink, &Fam::Mono.family());
}

/// A cover laid out for `rest` but drawn in `shown` (animations scale it
/// instead of laying it out again every frame).
fn rcover_at(app: &App, painter: &egui::Painter, rest: Rect, shown: Rect, id: &str, url: impl FnOnce() -> String, radius: u8) {
    let pal = th::palette_for(id);
    let c = app.art.get(id, url);
    let bg = cover_bg(app, id, c.as_deref());
    painter.rect_filled(shown, CornerRadius::same(radius), bg);
    let cols = if rest.width() < 100.0 { (rest.width() / 4.0) as usize } else { (rest.width() / 6.4) as usize }.clamp(9, 48);
    let inset = |r: Rect| r.shrink(r.width() * 0.08);
    art::paint_scaled(painter, inset(rest), inset(shown), c.as_deref(), art::hash(id), cols, pal.ink, &Fam::Mono.family());
}

fn heart(p: &egui::Painter, c: Pos2, filled: bool, col: Color32) {
    text(p, c, Align2::CENTER_CENTER, if filled { "♥" } else { "♡" }, f(21.0, Fam::Body), col, 0.0, None);
}

fn play_glyph(app: &App, p: &egui::Painter, c: Pos2, s: f32, col: Color32) {
    if app.state == State::Loading || app.resuming.is_some() {
        let t = app.started.elapsed().as_secs_f32();
        for k in 0..3 {
            let a = t * 5.0 + k as f32 * 2.1;
            p.circle_filled(c + vec2(a.cos(), a.sin()) * s * 0.45, s * 0.1, col.gamma_multiply(0.5 + 0.5 * k as f32 / 2.0));
        }
    } else if app.is_paused() || app.state != State::Playing {
        icon_play(p, c + vec2(s * 0.08, 0.0), s, col);
    } else {
        icon_pause(p, c, s * 0.95, col);
    }
}

fn chevron(p: &egui::Painter, c: Pos2, s: f32, dir: &str, col: Color32) {
    let st = Stroke::new(2.2, col);
    let pts = match dir {
        "left" => vec![c + vec2(s * 0.25, -s * 0.5), c + vec2(-s * 0.25, 0.0), c + vec2(s * 0.25, s * 0.5)],
        "right" => vec![c + vec2(-s * 0.25, -s * 0.5), c + vec2(s * 0.25, 0.0), c + vec2(-s * 0.25, s * 0.5)],
        "up" => vec![c + vec2(-s * 0.5, s * 0.25), c + vec2(0.0, -s * 0.25), c + vec2(s * 0.5, s * 0.25)],
        _ => vec![c + vec2(-s * 0.5, -s * 0.25), c + vec2(0.0, s * 0.25), c + vec2(s * 0.5, -s * 0.25)],
    };
    p.add(Shape::line(pts, st));
}

fn dots(p: &egui::Painter, c: Pos2, col: Color32) {
    for dx in [-7.0, 0.0, 7.0] {
        p.circle_filled(c + vec2(dx, 0.0), 2.2, col);
    }
}

fn magnifier(p: &egui::Painter, c: Pos2, col: Color32) {
    p.circle_stroke(c + vec2(-2.0, -2.0), 6.5, Stroke::new(2.0, col));
    p.line_segment([c + vec2(2.8, 2.8), c + vec2(8.0, 8.0)], Stroke::new(2.2, col));
}

/// A rounded button; `filled` uses the accent colour.
fn pill(ui: &Ui, p: &egui::Painter, r: Rect, label: &str, filled: bool, id: &str) -> bool {
    let resp = click(ui, r, id);
    let down = resp.is_pointer_button_down_on();
    if filled {
        p.rect_filled(r, CornerRadius::same((r.height() / 2.0) as u8), accent().gamma_multiply(if down { 0.8 } else { 1.0 }));
        text(p, r.center(), Align2::CENTER_CENTER, label, f(15.0, Fam::Medium), Color32::WHITE, 0.0, None);
    } else {
        p.rect_filled(r, CornerRadius::same((r.height() / 2.0) as u8), Color32::from_white_alpha(if down { 30 } else { 16 }));
        text(p, r.center(), Align2::CENTER_CENTER, label, f(15.0, Fam::Medium), lk().text, 0.0, None);
    }
    resp.clicked()
}

/// A row of segments ("Songs | Albums"); returns the tapped one.
fn segmented(ui: &Ui, p: &egui::Painter, r: Rect, options: &[&str], selected: usize, id: &str) -> Option<usize> {
    p.rect_filled(r, CornerRadius::same(10), lk().card);
    let w = r.width() / options.len() as f32;
    let mut out = None;
    for (i, o) in options.iter().enumerate() {
        let cell = Rect::from_min_size(pos2(r.left() + i as f32 * w, r.top()), vec2(w, r.height())).shrink(3.0);
        let resp = click(ui, cell, (id, i));
        if i == selected {
            p.rect_filled(cell, CornerRadius::same(8), lk().card_hi);
        }
        text(p, cell.center(), Align2::CENTER_CENTER, o, f(14.0, if i == selected { Fam::Medium } else { Fam::Body }), if i == selected { lk().text } else { lk().muted }, 0.0, Some(cell.width() - 8.0));
        if resp.clicked() {
            out = Some(i);
        }
    }
    out
}

/// A big page title. Returns the rect it used.
fn title(ui: &mut Ui, s: &str) -> Rect {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 62.0), Sense::hover());
    text(ui.painter(), pos2(r.left() + M, r.bottom() - 8.0), Align2::LEFT_BOTTOM, s, f(30.0, Fam::Display), lk().text, -1.0, Some(w - 2.0 * M - 90.0));
    r
}

/// A row with a back arrow (and an optional title).
fn back_row(app: &mut App, ui: &mut Ui, label_s: &str) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 50.0), Sense::hover());
    let p = ui.painter().clone();
    let b = Rect::from_min_size(pos2(r.left() + 6.0, r.top() + 3.0), vec2(44.0, 44.0));
    let resp = click(ui, b, "m-back");
    chevron(&p, b.center(), 16.0, "left", lk().text);
    if !label_s.is_empty() {
        text(&p, pos2(b.right() + 4.0, b.center().y), Align2::LEFT_CENTER, label_s, f(15.0, Fam::Medium), lk().text, 0.0, Some(w - 80.0));
    }
    if resp.clicked() {
        app.go_back();
    }
}

fn section(ui: &mut Ui, s: &str, sub: &str, action: Option<&str>) -> bool {
    let w = ui.available_width();
    let h = if sub.is_empty() { 46.0 } else { 62.0 };
    let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let p = ui.painter().clone();
    text(&p, pos2(r.left() + M, r.top() + 14.0), Align2::LEFT_TOP, s, f(20.0, Fam::Display), lk().text, -0.5, Some(w - 2.0 * M - 70.0));
    if !sub.is_empty() {
        text(&p, pos2(r.left() + M, r.top() + 40.0), Align2::LEFT_TOP, sub, f(12.5, Fam::Body), lk().muted, 0.0, Some(w - 2.0 * M));
    }
    let mut clicked = false;
    if let Some(a) = action {
        let ar = Rect::from_min_size(pos2(r.right() - M - 70.0, r.top() + 8.0), vec2(70.0, 32.0));
        let resp = click(ui, ar, ("m-sec-act", s));
        text(&p, pos2(ar.right(), ar.center().y), Align2::RIGHT_CENTER, a, f(13.0, Fam::Medium), lk().muted, 0.0, None);
        clicked = resp.clicked();
    }
    clicked
}

fn empty_state(ui: &mut Ui, head: &str, body: &str) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 150.0), Sense::hover());
    let p = ui.painter().clone();
    text(&p, pos2(r.center().x, r.top() + 34.0), Align2::CENTER_CENTER, "♪", f(28.0, Fam::Body), lk().dim, 0.0, None);
    text(&p, pos2(r.center().x, r.top() + 68.0), Align2::CENTER_TOP, head, f(16.0, Fam::Medium), lk().text, 0.0, Some(w - 2.0 * M));
    let g = th::layout_wrap(&p, body, f(13.0, Fam::Body), lk().muted, 0.0, w - 4.0 * M, 3, None);
    let gw = g.size().x;
    p.galley(pos2(r.center().x - gw / 2.0, r.top() + 94.0), g, lk().muted);
}

// ---------- song rows ----------

/// Song rows: tap to play, ⋯ (or long press) for more.
fn rows(app: &mut App, ui: &mut Ui, tracks: &[Track], id: &str, kind: u8) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, tracks.len() as f32 * ROW_H), Sense::hover());
    let p = ui.painter().clone();
    let clip = ui.clip_rect();
    let playing = app.now.as_ref().map(|t| t.id.clone());
    let t_anim = app.started.elapsed().as_secs_f32();
    for (i, t) in tracks.iter().enumerate() {
        let r = Rect::from_min_size(pos2(rect.left(), rect.top() + i as f32 * ROW_H), vec2(w, ROW_H));
        if !clip.intersects(r) {
            continue;
        }
        let more = Rect::from_center_size(pos2(r.right() - M - 10.0, r.center().y), vec2(48.0, 48.0));
        let resp = ui.interact(r, ui.scope_id().with((id, i)), Sense::click());
        let mresp = click(ui, more, (id, "more", i));
        if resp.is_pointer_button_down_on() && !mresp.hovered() {
            p.rect_filled(r, CornerRadius::ZERO, lk().card);
        }
        let cov = Rect::from_min_size(pos2(r.left() + M, r.top() + 10.0), vec2(48.0, 48.0));
        rcover(app, &p, cov, &t.id, || t.cover_url(), 8);
        let is_now = playing.as_deref() == Some(t.id.as_str());
        let tx = cov.right() + 14.0;
        let tw = more.left() - tx - 4.0;
        let mut title_x = tx;
        if is_now && app.state == State::Playing && !app.is_paused() {
            let bars = ["▁", "▃", "▅", "▇"];
            let s: String = (0..3).map(|k| bars[((t_anim * 7.0 + k as f32 * 1.7).sin().abs() * 3.99) as usize]).collect();
            let br = text(&p, pos2(tx, r.center().y - 2.0), Align2::LEFT_BOTTOM, &s, f(11.0, Fam::Mono), song_accent(app), 0.0, None);
            title_x = br.right() + 6.0;
            ui.ctx().request_repaint_after(Duration::from_millis(120));
        }
        text(&p, pos2(title_x, r.center().y - 1.0), Align2::LEFT_BOTTOM, &t.title, f(15.5, Fam::Medium), if is_now { song_accent(app) } else { lk().text }, 0.0, Some(tw - (title_x - tx)));
        let mut sub = t.artist.clone();
        if let Some(d) = t.duration_secs {
            sub = if sub.is_empty() { fmt_clock(d) } else { format!("{sub} · {}", fmt_clock(d)) };
        }
        let mut sx = tx;
        if app.lib.local_file(&t.id).is_some() {
            let dr = text(&p, pos2(tx, r.center().y + 3.0), Align2::LEFT_TOP, "↓", f(12.5, Fam::MonoMed), accent(), 0.0, None);
            sx = dr.right() + 5.0;
        }
        text(&p, pos2(sx, r.center().y + 3.0), Align2::LEFT_TOP, &sub, f(13.0, Fam::Body), lk().muted, 0.0, Some(tw - (sx - tx)));
        dots(&p, more.center(), lk().muted);

        let sheet = Sheet { track: t.clone(), idx: i, kind };
        if mresp.clicked() || resp.long_touched() || resp.secondary_clicked() {
            open_sheet(ui, sheet);
        } else if resp.clicked() {
            app.play_at(tracks.to_vec(), i);
        }
    }
}

/// "Play" + "Shuffle" buttons over a list.
fn play_shuffle(app: &mut App, ui: &mut Ui, tracks: &[Track], id: &str) {
    if tracks.is_empty() {
        return;
    }
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 64.0), Sense::hover());
    let p = ui.painter().clone();
    let bw = (w - 2.0 * M - 12.0) / 2.0;
    let a = Rect::from_min_size(pos2(r.left() + M, r.top() + 8.0), vec2(bw, 46.0));
    let b = Rect::from_min_size(pos2(a.right() + 12.0, r.top() + 8.0), vec2(bw, 46.0));
    if pill(ui, &p, a, "▶  Play", true, &format!("{id}-play")) {
        app.shuffle = false;
        app.play_at(tracks.to_vec(), 0);
    }
    if pill(ui, &p, b, "⤨  Shuffle", false, &format!("{id}-shuf")) {
        app.shuffle = true;
        app.play_at(tracks.to_vec(), fastrand::usize(..tracks.len()));
    }
}

// ---------- pages ----------

/// Grey blocks where Home's content goes, shown under the opening animation
/// and faded out as the real page fades in.
fn home_skeleton(ui: &Ui, rect: Rect, alpha: f32) {
    if alpha <= 0.01 {
        return;
    }
    let p = ui.painter().with_clip_rect(rect);
    let t = ui.input(|i| i.time) as f32;
    let a = |i: usize| -> Color32 {
        let s = 0.5 + 0.5 * (t * 2.6 - i as f32 * 0.4).sin();
        Color32::from_white_alpha(((10.0 + 10.0 * s) * alpha) as u8)
    };
    let x = rect.left() + M;
    let w = rect.width() - 2.0 * M;
    let cr = CornerRadius::same(8);
    p.rect_filled(Rect::from_min_size(pos2(x, rect.top() + 46.0), vec2(w * 0.6, 30.0)), cr, a(0));
    let cw = (w - 10.0) / 2.0;
    for i in 0..6 {
        let r = Rect::from_min_size(pos2(x + (i % 2) as f32 * (cw + 10.0), rect.top() + 92.0 + (i / 2) as f32 * 66.0), vec2(cw, 56.0));
        p.rect_filled(r, cr, a(i + 1));
    }
    p.rect_filled(Rect::from_min_size(pos2(x, rect.top() + 306.0), vec2(w, 190.0)), CornerRadius::same(16), a(7));
    p.rect_filled(Rect::from_min_size(pos2(x, rect.top() + 520.0), vec2(w * 0.45, 22.0)), cr, a(8));
    for i in 0..4 {
        p.rect_filled(Rect::from_min_size(pos2(x, rect.top() + 556.0 + i as f32 * 62.0), vec2(48.0, 48.0)), cr, a(9 + i));
        p.rect_filled(Rect::from_min_size(pos2(x + 60.0, rect.top() + 566.0 + i as f32 * 62.0), vec2(w * 0.5, 12.0)), CornerRadius::same(5), a(9 + i));
    }
    ui.ctx().request_repaint();
}

fn page(app: &mut App, ui: &mut Ui, rect: Rect) {
    if let Some(u) = intro(app) {
        home_skeleton(ui, rect, 1.0 - ((u - 0.45) / 0.45).clamp(0.0, 1.0));
    }
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
    child.set_clip_rect(rect);
    let ui = &mut child;
    if let View::Search(s) = app.view.clone() {
        page_fade(app, ui, "m-search");
        search_page_m(app, ui, s);
        return;
    }
    let salt = match &app.view {
        View::Album(a) => format!("m-album-{}", a.album.browse_id),
        View::List(t, _) => format!("m-list-{t}"),
        v => format!("m-{:?}", nav_of(v)),
    };
    page_fade(app, ui, &salt);
    egui::ScrollArea::vertical().id_salt(salt).auto_shrink(false).scroll_source(if app.now_view { egui::scroll_area::ScrollSource::NONE } else { egui::scroll_area::ScrollSource::ALL }).show(ui, |ui| {
        match app.view.clone() {
            View::Home => home_m(app, ui),
            View::Album(a) => album_m(app, ui, a),
            View::List(name, tracks) => {
                back_row(app, ui, "");
                title(ui, &name);
                play_shuffle(app, ui, &tracks, "m-list");
                rows(app, ui, &tracks, "m-list", 0);
            }
            View::Liked | View::Downloads | View::History => library_m(app, ui),
            View::Settings => settings_m(app, ui),
            View::Import => import_m(app, ui),
            View::Search(_) => {}
        }
        ui.add_space(24.0);
    });
}

/// A new page fades in and rises a little; the opening animation fades
/// everything in too.
fn page_fade(app: &App, ui: &mut Ui, key: &str) {
    let ctx = ui.ctx().clone();
    let id = Id::unique("m-page-fade");
    let (last, since): (String, f64) = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    let now = ctx.input(|i| i.time);
    let since = if last != key {
        ctx.data_mut(|d| d.insert_temp(id, (key.to_string(), now)));
        if last.is_empty() { -1.0 } else { now }
    } else {
        since
    };
    let mut k = if since < 0.0 || !motion::motion_on() { 1.0 } else { ((now - since) as f32 / 0.26).clamp(0.0, 1.0) };
    if let Some(u) = intro(app) {
        k = k.min(((u - 0.45) / 0.5).clamp(0.0, 1.0));
    }
    if k < 1.0 {
        let e = ease(k);
        ui.set_opacity(e);
        ui.add_space((1.0 - e) * 18.0);
        ctx.request_repaint();
    }
}

fn home_m(app: &mut App, ui: &mut Ui) {
    let w = ui.available_width();
    let inner = w - 2.0 * M;
    {
        let (r, _) = ui.allocate_exact_size(vec2(w, 92.0), Sense::hover());
        let p = ui.painter().clone();
        // the logo the opening animation lands on, then the name
        let logo = Rect::from_min_size(pos2(r.left() + M - 3.0, r.top() + 8.0), vec2(32.0, 32.0));
        ui.ctx().data_mut(|d| d.insert_temp(kicker_id(), logo));
        let intro_u = intro(app);
        if intro_u.is_none() {
            if let Some(tex) = logo_big(ui.ctx()) {
                p.image(tex.id(), logo, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
        }
        // the name types itself out as the logo arrives
        let reveal = intro_u.map(|u| ((u - 0.55) / 0.4).clamp(0.0, 1.0)).unwrap_or(1.0);
        if reveal > 0.0 {
            let tp = pos2(logo.right() + 8.0, logo.center().y);
            let tr = text(&p, tp, Align2::LEFT_CENTER, "TUNEBOX", f(11.0, Fam::MonoMed), Color32::TRANSPARENT, 2.4, None);
            let clip = Rect::from_min_size(tr.min - vec2(2.0, 4.0), vec2((tr.width() + 4.0) * reveal, tr.height() + 8.0));
            text(&p.with_clip_rect(clip), tp, Align2::LEFT_CENTER, "TUNEBOX", f(11.0, Fam::MonoMed), accent(), 2.4, None);
        }
        text(&p, pos2(r.left() + M, r.top() + 46.0), Align2::LEFT_TOP, greeting(), f(30.0, Fam::Display), lk().text, -1.0, Some(inner));
        if intro_u.is_some() {
            ui.ctx().request_repaint();
        }
    }
    update_banner(app, ui);

    // quick picks: the last few songs, two to a row
    let mut seen = std::collections::HashSet::new();
    let recent: Vec<Track> = app.lib.history.iter().filter(|t| seen.insert(t.id.clone())).take(6).cloned().collect();
    if !recent.is_empty() {
        let cw = (inner - 10.0) / 2.0;
        let ch = 56.0;
        let n_rows = recent.len().div_ceil(2);
        let (r, _) = ui.allocate_exact_size(vec2(w, n_rows as f32 * (ch + 10.0) + 6.0), Sense::hover());
        let p = ui.painter().clone();
        for (i, t) in recent.iter().enumerate() {
            let c = Rect::from_min_size(pos2(r.left() + M + (i % 2) as f32 * (cw + 10.0), r.top() + (i / 2) as f32 * (ch + 10.0)), vec2(cw, ch));
            let resp = click(ui, c, ("m-quick", i));
            p.rect_filled(c, CornerRadius::same(8), if resp.is_pointer_button_down_on() { lk().card_hi } else { lk().card });
            rcover(app, &p, Rect::from_min_size(c.min, vec2(ch, ch)), &t.id, || t.cover_url(), 8);
            let g = th::layout_wrap(&p, &t.title, f(13.0, Fam::Medium), lk().text, 0.0, cw - ch - 20.0, 2, None);
            let gy = c.center().y - g.size().y / 2.0;
            p.galley(pos2(c.left() + ch + 10.0, gy), g, lk().text);
            if resp.clicked() {
                app.play_at(recent.clone(), i);
            }
            if resp.long_touched() || resp.secondary_clicked() {
                open_sheet(ui, Sheet { track: t.clone(), idx: i, kind: 0 });
            }
        }
    }

    // the featured card
    ui.add_space(14.0);
    let featured = app.now.clone().or_else(|| app.lib.history.first().cloned());
    {
        let (r, _) = ui.allocate_exact_size(vec2(w, 190.0), Sense::hover());
        let c = Rect::from_min_size(pos2(r.left() + M, r.top()), vec2(inner, 190.0));
        let p = ui.painter().clone();
        match &featured {
            Some(t) => {
                let mut pal = th::palette_for(&t.id);
                let cv0 = app.art.get(&t.id, || t.cover_url());
                pal.bg = if art::tone().is_some() { cover_bg(app, &t.id, cv0.as_deref()) } else { pal.bg };
                p.rect_filled(c, CornerRadius::same(16), pal.bg);
                let art_r = Rect::from_min_max(pos2(c.left() + c.width() * 0.52, c.top() + 14.0), c.max - vec2(14.0, 14.0));
                let cov = app.art.get(&t.id, || t.cover_url());
                art::paint(&p, art_r, cov.as_deref(), art::hash(&t.id), 30, pal.ink, &Fam::Mono.family());
                let light = { let b = pal.bg; 0.299 * b.r() as f32 + 0.587 * b.g() as f32 + 0.114 * b.b() as f32 > 160.0 };
                let fg = if light { Color32::from_rgb(24, 24, 26) } else { Color32::WHITE };
                let playing = app.now.as_ref().is_some_and(|n| n.id == t.id) && app.state != State::Idle;
                text(&p, c.min + vec2(18.0, 18.0), Align2::LEFT_TOP, if playing { "NOW PLAYING" } else { "PICK UP WHERE YOU LEFT OFF" }, f(10.5, Fam::MonoMed), pal.ink, 1.8, Some(c.width() * 0.6));
                let g = th::layout_wrap(&p, &t.title, f(24.0, Fam::Display), fg, -0.8, c.width() * 0.5, 2, Some(25.0));
                let gh = g.size().y;
                p.galley(pos2(c.left() + 18.0, c.top() + 44.0), g, fg);
                text(&p, pos2(c.left() + 18.0, c.top() + 50.0 + gh), Align2::LEFT_TOP, &t.artist, f(13.5, Fam::Body), fg.gamma_multiply(0.75), 0.0, Some(c.width() * 0.5));
                let pc = pos2(c.left() + 42.0, c.bottom() - 40.0);
                let resp = click(ui, Rect::from_center_size(pc, vec2(52.0, 52.0)), "m-feat-play");
                p.circle_filled(pc, 24.0, fg);
                let bg = if light { Color32::WHITE } else { Color32::BLACK };
                if playing && !app.is_paused() { icon_pause(&p, pc, 16.0, bg) } else { icon_play(&p, pc + vec2(2.0, 0.0), 17.0, bg) }
                let open = click(ui, c, "m-feat");
                if resp.clicked() {
                    if app.now.as_ref().is_some_and(|n| n.id == t.id) {
                        app.toggle_pause();
                    } else {
                        app.play_at(vec![t.clone()], 0);
                    }
                } else if open.clicked() && playing {
                    app.now_view = true;
                }
            }
            None => {
                let pal = th::PALETTES[0];
                p.rect_filled(c, CornerRadius::same(16), pal.bg);
                art::paint(&p, Rect::from_min_max(pos2(c.left() + c.width() * 0.55, c.top() + 14.0), c.max - vec2(14.0, 14.0)), None, 7, 30, pal.ink, &Fam::Mono.family());
                text(&p, c.min + vec2(18.0, 18.0), Align2::LEFT_TOP, "WELCOME TO TUNEBOX", f(10.5, Fam::MonoMed), pal.ink, 1.8, None);
                text_wrap(&p, c.min + vec2(18.0, 44.0), "Find something to play", f(24.0, Fam::Display), Color32::WHITE, -0.8, c.width() * 0.55, 2, Some(25.0));
                let b = Rect::from_min_size(pos2(c.left() + 18.0, c.bottom() - 62.0), vec2(120.0, 44.0));
                let resp = click(ui, b, "m-welcome-search");
                p.rect_filled(b, CornerRadius::same(22), Color32::WHITE);
                text(&p, b.center(), Align2::CENTER_CENTER, "Search", f(15.0, Fam::Medium), Color32::BLACK, 0.0, None);
                if resp.clicked() {
                    app.go(empty_search());
                    app.focus_search = true;
                }
            }
        }
    }

    // recommendation sections as tile grids, with the charts in between
    let sections = app.recs.clone();
    let charts = if app.settings.show_charts { app.charts.clone() } else { vec![] };
    if sections.is_empty() && charts.is_empty() {
        ui.add_space(20.0);
        if app.settings.show_charts && app.charts_loading {
            chart_skeleton(ui);
        } else {
            empty_state(ui, if app.recs_loading { "Finding songs for you…" } else { "Nothing here yet" }, "Play a few songs and recommendations show up here.");
        }
    }
    if let Some(c) = charts.first() {
        chart_card(app, ui, c, 0);
    }
    let cols = if inner >= 560.0 { 3 } else { 2 };
    let gap = 14.0;
    let tile = (inner - gap * (cols - 1) as f32) / cols as f32;
    for (si, sec) in sections.iter().enumerate() {
        if si > 0 {
            if let Some(c) = charts.get(si) {
                chart_card(app, ui, c, si);
            }
        }
        ui.add_space(8.0);
        if section(ui, &sec.title, &sec.subtitle, Some("See all")) {
            app.go(View::List(sec.title.clone(), sec.tracks.clone()));
        }
        let list: Vec<Track> = sec.tracks.iter().take(cols * 2).cloned().collect();
        let n_rows = list.len().div_ceil(cols);
        let cell_h = tile + 52.0;
        let (r, _) = ui.allocate_exact_size(vec2(w, n_rows as f32 * cell_h), Sense::hover());
        let p = ui.painter().clone();
        for (i, t) in list.iter().enumerate() {
            let c = Rect::from_min_size(pos2(r.left() + M + (i % cols) as f32 * (tile + gap), r.top() + (i / cols) as f32 * cell_h), vec2(tile, tile));
            let resp = click(ui, Rect::from_min_size(c.min, vec2(tile, cell_h - 8.0)), ("m-rec", si, i));
            rcover(app, &p, c, &t.id, || t.cover_url(), 10);
            text(&p, pos2(c.left(), c.bottom() + 8.0), Align2::LEFT_TOP, &t.title, f(14.0, Fam::Medium), lk().text, 0.0, Some(tile));
            text(&p, pos2(c.left(), c.bottom() + 27.0), Align2::LEFT_TOP, &t.artist, f(12.5, Fam::Body), lk().muted, 0.0, Some(tile));
            if resp.clicked() {
                app.play_at(sec.tracks.clone(), i);
            }
            if resp.long_touched() || resp.secondary_clicked() {
                open_sheet(ui, Sheet { track: t.clone(), idx: i, kind: 0 });
            }
        }
    }
    // charts left over (when there are fewer recommendation sections)
    for (ci, c) in charts.iter().enumerate().skip(sections.len().max(1)) {
        chart_card(app, ui, c, ci);
    }
}

/// A chart: the top five as numbered rows, "See all" for the rest.
fn chart_card(app: &mut App, ui: &mut Ui, c: &crate::charts::Chart, ci: usize) {
    let w = ui.available_width();
    let inner = w - 2.0 * M;
    ui.add_space(10.0);
    if section(ui, &c.title, &c.subtitle, Some("See all")) {
        app.go(View::List(c.title.clone(), c.tracks.clone()));
    }
    let n = c.tracks.len().min(5);
    let row_h = 62.0;
    let (r, _) = ui.allocate_exact_size(vec2(w, n as f32 * row_h + 12.0), Sense::hover());
    let card = Rect::from_min_size(pos2(r.left() + M, r.top()), vec2(inner, n as f32 * row_h + 12.0));
    let p = ui.painter().clone();
    p.rect_filled(card, CornerRadius::same(18), lk().card);
    // a wash of the chart's top song colour
    if let Some(t0) = c.tracks.first() {
        let tint = th::palette_for(&t0.id).bg;
        motion::glow(&p.with_clip_rect(card), pos2(card.right() - 30.0, card.top() + 20.0), card.width() * 0.6, tint.gamma_multiply(0.45));
    }
    for i in 0..n {
        let t = &c.tracks[i];
        let row = Rect::from_min_size(pos2(card.left() + 6.0, card.top() + 6.0 + i as f32 * row_h), vec2(card.width() - 12.0, row_h));
        let resp = click(ui, row, ("m-chart", ci, i));
        let k = motion::press(ui, &resp);
        if k > 0.01 {
            p.rect_filled(row, CornerRadius::same(12), Color32::from_white_alpha((k * 14.0) as u8));
        }
        let rank_col = if i < 3 { accent() } else { lk().muted };
        text(&p, pos2(row.left() + 22.0, row.center().y), Align2::CENTER_CENTER, &(i + 1).to_string(), f(if i < 3 { 20.0 } else { 17.0 }, Fam::Display), rank_col, -0.5, None);
        let cov0 = Rect::from_min_size(pos2(row.left() + 44.0, row.top() + 7.0), vec2(48.0, 48.0));
        let cov = motion::pressed_rect(cov0, k);
        rcover_at(app, &p, cov0, cov, &t.id, || t.cover_url(), 8);
        let tx = cov.right() + 12.0;
        let tw = row.right() - 12.0 - tx;
        let playing = app.now.as_ref().is_some_and(|n| n.id == t.id);
        text(&p, pos2(tx, row.center().y - 1.0), Align2::LEFT_BOTTOM, &t.title, f(15.0, Fam::Medium), if playing { song_accent(app) } else { lk().text }, 0.0, Some(tw));
        text(&p, pos2(tx, row.center().y + 3.0), Align2::LEFT_TOP, &t.artist, f(12.5, Fam::Body), lk().muted, 0.0, Some(tw));
        if resp.clicked() {
            buzz(app, "tap");
            app.play_at(c.tracks.clone(), i);
        }
        if resp.long_touched() || resp.secondary_clicked() {
            buzz(app, "strong");
            open_sheet(ui, Sheet { track: t.clone(), idx: i, kind: 0 });
        }
    }
}

/// Grey placeholder rows that shimmer while the charts load.
fn chart_skeleton(ui: &mut Ui) {
    let w = ui.available_width();
    let inner = w - 2.0 * M;
    let (r, _) = ui.allocate_exact_size(vec2(w, 30.0 + 5.0 * 62.0), Sense::hover());
    let p = ui.painter().clone();
    let t = ui.input(|i| i.time) as f32;
    let shimmer = |i: usize| 14 + ((t * 2.4 - i as f32 * 0.35).sin() * 0.5 + 0.5).mul_add(12.0, 0.0) as u8;
    p.rect_filled(Rect::from_min_size(pos2(r.left() + M, r.top()), vec2(150.0, 18.0)), CornerRadius::same(6), Color32::from_white_alpha(shimmer(0)));
    for i in 0..5 {
        let y = r.top() + 32.0 + i as f32 * 62.0;
        p.rect_filled(Rect::from_min_size(pos2(r.left() + M, y), vec2(48.0, 48.0)), CornerRadius::same(8), Color32::from_white_alpha(shimmer(i)));
        p.rect_filled(Rect::from_min_size(pos2(r.left() + M + 60.0, y + 8.0), vec2(inner * 0.55, 13.0)), CornerRadius::same(5), Color32::from_white_alpha(shimmer(i)));
        p.rect_filled(Rect::from_min_size(pos2(r.left() + M + 60.0, y + 28.0), vec2(inner * 0.3, 11.0)), CornerRadius::same(5), Color32::from_white_alpha(shimmer(i + 1)));
    }
    text(&p, pos2(r.center().x, r.bottom() - 4.0), Align2::CENTER_BOTTOM, "loading the charts…", f(12.0, Fam::Mono), lk().dim, 0.0, None);
    ui.ctx().request_repaint_after(Duration::from_millis(33));
}

/// The background of a sheet that slides up: solid, even in glassy looks.
fn sheet_bg(p: &egui::Painter, r: Rect) {
    let cr = CornerRadius { nw: 20, ne: 20, sw: 0, se: 0 };
    p.rect_filled(r, cr, lk().bg2.lerp_to_gamma(lk().bg, 0.5));
    p.rect_filled(r, cr, lk().card);
    if lk().glow.a() > 0 {
        motion::glow(&p.with_clip_rect(r), pos2(r.center().x, r.top()), r.width() * 0.8, lk().glow.gamma_multiply(0.15));
    }
}

fn ui_hide_banner_off(ui: &Ui) {
    ui.ctx().data_mut(|d| d.insert_temp(Id::unique("m-update-hidden"), false));
}

/// "A new version is out" on Home, with the download progress.
fn update_banner(app: &mut App, ui: &mut Ui) {
    let (ver, progress, installing, error) = {
        let s = crate::updater::lock(&app.update);
        let Some(rel) = &s.available else { return };
        (rel.version.clone(), s.progress, s.installing, s.error.clone())
    };
    if ui.ctx().data(|d| d.get_temp::<bool>(Id::unique("m-update-hidden"))).unwrap_or(false) {
        return;
    }
    let w = ui.available_width();
    let inner = w - 2.0 * M;
    let h = 92.0;
    let (r, _) = ui.allocate_exact_size(vec2(w, h + 14.0), Sense::hover());
    let card = Rect::from_min_size(pos2(r.left() + M, r.top()), vec2(inner, h));
    let p = ui.painter().clone();
    let a = accent();
    p.rect_filled(card, CornerRadius::same(18), a.lerp_to_gamma(Color32::BLACK, 0.55));
    motion::glow(&p.with_clip_rect(card), pos2(card.right() - 40.0, card.top() + 10.0), 140.0, a.gamma_multiply(0.6));
    text(&p, card.min + vec2(18.0, 16.0), Align2::LEFT_TOP, "UPDATE AVAILABLE", f(10.0, Fam::MonoMed), Color32::from_white_alpha(200), 1.6, None);
    let line = match (progress, installing, &error) {
        (_, _, Some(e)) => e.clone(),
        (Some(pr), _, _) => format!("Downloading {} … {}%", ver, (pr * 100.0) as u32),
        (None, true, _) => "Opening the installer…".to_string(),
        _ => format!("tunebox {ver} is here"),
    };
    text(&p, card.min + vec2(18.0, 36.0), Align2::LEFT_TOP, &line, f(17.0, Fam::Medium), Color32::WHITE, 0.0, Some(inner - 150.0));
    if let Some(pr) = progress {
        let bar = Rect::from_min_size(pos2(card.left() + 18.0, card.bottom() - 18.0), vec2(inner - 36.0, 4.0));
        p.rect_filled(bar, CornerRadius::same(2), Color32::from_white_alpha(40));
        p.rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * pr, 4.0)), CornerRadius::same(2), Color32::WHITE);
    } else {
        text(&p, card.min + vec2(18.0, 60.0), Align2::LEFT_TOP, "new features and fixes", f(12.5, Fam::Body), Color32::from_white_alpha(190), 0.0, None);
        let b = Rect::from_min_size(pos2(card.right() - 112.0, card.center().y - 20.0), vec2(96.0, 40.0));
        let resp = click(ui, b, "m-update-go");
        let k = motion::press(ui, &resp);
        let b = motion::pressed_rect(b, k);
        p.rect_filled(b, CornerRadius::same(20), Color32::WHITE);
        text(&p, b.center(), Align2::CENTER_CENTER, if installing { "Install" } else { "Update" }, f(14.5, Fam::Medium), Color32::BLACK, 0.0, None);
        if resp.clicked() {
            buzz(app, "tap");
            crate::updater::lock(&app.update).installing = false;
            crate::updater::install(&app.update, ui.ctx().clone());
        }
        let x = Rect::from_center_size(pos2(card.right() - 14.0, card.top() + 14.0), vec2(28.0, 28.0));
        if click(ui, x, "m-update-x").clicked() {
            ui.ctx().data_mut(|d| d.insert_temp(Id::unique("m-update-hidden"), true));
        }
        text(&p, x.center(), Align2::CENTER_CENTER, "×", f(16.0, Fam::Body), Color32::from_white_alpha(170), 0.0, None);
    }
}

fn search_page_m(app: &mut App, ui: &mut Ui, s: SearchView) {
    let w = ui.available_width();
    title(ui, "Search");
    // the search field
    let (fr, _) = ui.allocate_exact_size(vec2(w, 60.0), Sense::hover());
    let field = Rect::from_min_size(pos2(fr.left() + M, fr.top() + 4.0), vec2(w - 2.0 * M, 48.0));
    let p = ui.painter().clone();
    p.rect_filled(field, CornerRadius::same(12), lk().card);
    magnifier(&p, pos2(field.left() + 22.0, field.center().y), lk().muted);
    // a tap anywhere on the box starts typing
    if click(ui, field, "m-search-field").clicked() {
        app.focus_search = true;
    }
    let has_text = !app.query.is_empty();
    let edit_r = Rect::from_min_max(pos2(field.left() + 44.0, field.top() + 13.0), pos2(field.right() - if has_text { 44.0 } else { 14.0 }, field.bottom() - 11.0));
    let resp = ui.put(
        edit_r,
        egui::TextEdit::singleline(&mut app.query)
            .id(Id::unique("m-search-box"))
            .frame(egui::Frame::NONE)
            .hint_text(egui::RichText::new("Songs, artists, albums").color(lk().dim).font(f(15.5, Fam::Body)))
            .font(f(15.5, Fam::Body))
            .text_color(lk().text)
            .margin(egui::Margin::ZERO),
    );
    if has_text {
        let x = Rect::from_center_size(pos2(field.right() - 22.0, field.center().y), vec2(40.0, 40.0));
        let xr = click(ui, x, "m-search-clear");
        p.circle_filled(x.center(), 10.0, lk().dim);
        text(&p, x.center(), Align2::CENTER_CENTER, "×", f(15.0, Fam::Medium), lk().bg, 0.0, None);
        if xr.clicked() {
            app.query.clear();
            app.query_changed();
            resp.request_focus();
        }
    }
    if app.focus_search {
        resp.request_focus();
        app.focus_search = false;
    }
    if resp.changed() {
        app.query_changed();
        app.suggest.open = !app.query.trim().is_empty();
    }
    let submit = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    if submit && !app.query.trim().is_empty() {
        let q = app.query.clone();
        app.suggest.open = false;
        app.start_search(&q);
        return;
    }
    let typing = resp.has_focus() && !app.query.trim().is_empty();

    let mut body = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(fr.left(), fr.bottom()), ui.max_rect().max)).layout(egui::Layout::top_down(egui::Align::Min)));
    let ui = &mut body;
    let salt = if typing { "m-sugg".to_string() } else { format!("m-search-{}-{:?}", s.query, s.tab == SearchTab::Songs) };
    egui::ScrollArea::vertical().id_salt(salt).auto_shrink(false).scroll_source(if app.now_view { egui::scroll_area::ScrollSource::NONE } else { egui::scroll_area::ScrollSource::ALL }).show(ui, |ui| {
        if typing || (app.suggest.open && s.query != app.query.trim()) {
            suggestions_m(app, ui);
        } else if s.query.is_empty() {
            browse_tiles(app, ui);
        } else {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::hover());
            let seg = Rect::from_min_size(pos2(r.left() + M, r.top() + 6.0), vec2(r.width() - 2.0 * M, 40.0));
            let sel = if s.tab == SearchTab::Songs { 0 } else { 1 };
            let p = ui.painter().clone();
            if let Some(i) = segmented(ui, &p, seg, &["Songs", "Albums"], sel, "m-seg-search") {
                if let View::Search(v) = &mut app.view {
                    v.tab = if i == 0 { SearchTab::Songs } else { SearchTab::Albums };
                }
            }
            match s.tab {
                SearchTab::Songs => {
                    if s.loading && s.songs.is_empty() {
                        empty_state(ui, "Searching…", &format!("Looking for “{}”", s.query));
                    } else if s.songs.is_empty() {
                        empty_state(ui, "No songs found", "Try different words, or check the spelling.");
                    }
                    rows(app, ui, &s.songs, "m-res", 0);
                }
                SearchTab::Albums => {
                    if s.albums.is_empty() {
                        empty_state(ui, if s.albums_loading { "Looking for albums…" } else { "No albums found" }, "");
                    }
                    album_rows(app, ui, &s.albums);
                }
            }
        }
        ui.add_space(24.0);
    });
}

fn suggestions_m(app: &mut App, ui: &mut Ui) {
    let q = app.query.trim().to_string();
    let w = ui.available_width();
    let p = ui.painter().clone();
    let mut texts: Vec<String> = vec![q.clone()];
    texts.extend(app.suggest.texts.iter().filter(|t| !t.eq_ignore_ascii_case(&q)).take(5).cloned());
    for (i, t) in texts.iter().enumerate() {
        let (r, _) = ui.allocate_exact_size(vec2(w, 50.0), Sense::hover());
        let resp = click(ui, r, ("m-sg-t", i));
        if resp.is_pointer_button_down_on() {
            p.rect_filled(r, CornerRadius::ZERO, lk().card);
        }
        magnifier(&p, pos2(r.left() + M + 8.0, r.center().y), lk().muted);
        text(&p, pos2(r.left() + M + 34.0, r.center().y), Align2::LEFT_CENTER, t, f(15.5, if i == 0 { Fam::Medium } else { Fam::Body }), lk().text, 0.0, Some(w - 2.0 * M - 70.0));
        // fill the box with this text without searching yet
        let fill = Rect::from_center_size(pos2(r.right() - M - 10.0, r.center().y), vec2(44.0, 44.0));
        let fresp = click(ui, fill, ("m-sg-fill", i));
        p.line_segment([fill.center() + vec2(5.0, 5.0), fill.center() + vec2(-5.0, -5.0)], Stroke::new(1.8, lk().muted));
        p.line_segment([fill.center() + vec2(-5.0, -5.0), fill.center() + vec2(1.0, -5.0)], Stroke::new(1.8, lk().muted));
        p.line_segment([fill.center() + vec2(-5.0, -5.0), fill.center() + vec2(-5.0, 1.0)], Stroke::new(1.8, lk().muted));
        if fresp.clicked() {
            app.query = format!("{t} ");
            app.query_changed();
            app.focus_search = true;
        } else if resp.clicked() {
            let t = t.clone();
            app.query = t.clone();
            app.suggest.open = false;
            ui.ctx().memory_mut(|m| m.request_focus(Id::NULL));
            app.start_search(&t);
            return;
        }
    }
    let local = app.local_matches(3);
    let songs: Vec<Track> = app.suggest.songs.iter().filter(|s| !local.iter().any(|l| l.id == s.id)).take(5).cloned().collect();
    if !songs.is_empty() {
        section(ui, "Songs", "", None);
        rows(app, ui, &songs, "m-sg-songs", 0);
    }
    if !local.is_empty() {
        section(ui, "From your music", "", None);
        rows(app, ui, &local, "m-sg-local", 0);
    }
    let albums: Vec<Album> = app.suggest.albums.iter().take(3).cloned().collect();
    if !albums.is_empty() {
        section(ui, "Albums", "", None);
        album_rows(app, ui, &albums);
    }
}

fn browse_tiles(app: &mut App, ui: &mut Ui) {
    section(ui, "Browse", "", None);
    let w = ui.available_width();
    let inner = w - 2.0 * M;
    let tiles = ["lo-fi beats", "punjabi hits", "bollywood", "chill", "hip hop", "90s hindi", "indie", "workout"];
    let cols = if inner >= 560.0 { 3 } else { 2 };
    let gap = 12.0;
    let tw = (inner - gap * (cols - 1) as f32) / cols as f32;
    let th_ = 96.0;
    let (r, _) = ui.allocate_exact_size(vec2(w, tiles.len().div_ceil(cols) as f32 * (th_ + gap)), Sense::hover());
    let p = ui.painter().clone();
    for (i, q) in tiles.iter().enumerate() {
        let c = Rect::from_min_size(pos2(r.left() + M + (i % cols) as f32 * (tw + gap), r.top() + (i / cols) as f32 * (th_ + gap)), vec2(tw, th_));
        let resp = click(ui, c, ("m-genre", i));
        let pal = th::PALETTES[i % th::PALETTES.len()];
        p.rect_filled(c, CornerRadius::same(12), pal.bg);
        art::paint(&p, Rect::from_min_max(pos2(c.center().x, c.top() + 12.0), c.max - vec2(8.0, 8.0)), None, art::hash(q), 18, pal.ink.gamma_multiply(0.8), &Fam::Mono.family());
        let light = { let b = pal.bg; 0.299 * b.r() as f32 + 0.587 * b.g() as f32 + 0.114 * b.b() as f32 > 160.0 };
        text_wrap(&p, c.min + vec2(14.0, 14.0), q, f(17.0, Fam::Display), if light { Color32::from_rgb(24, 24, 26) } else { Color32::WHITE }, -0.4, tw * 0.62, 2, None);
        if resp.clicked() {
            app.query = q.to_string();
            app.start_search(q);
        }
    }
}

fn album_rows(app: &mut App, ui: &mut Ui, albums: &[Album]) {
    let w = ui.available_width();
    let p = ui.painter().clone();
    for (i, a) in albums.iter().enumerate() {
        let (r, _) = ui.allocate_exact_size(vec2(w, 76.0), Sense::hover());
        let resp = click(ui, r, ("m-alb", &a.browse_id, i));
        if resp.is_pointer_button_down_on() {
            p.rect_filled(r, CornerRadius::ZERO, lk().card);
        }
        let cov = Rect::from_min_size(pos2(r.left() + M, r.top() + 8.0), vec2(60.0, 60.0));
        rcover(app, &p, cov, &a.browse_id, || a.cover_url(), 8);
        let tx = cov.right() + 14.0;
        let tw = r.right() - M - 24.0 - tx;
        text(&p, pos2(tx, r.center().y - 1.0), Align2::LEFT_BOTTOM, &a.title, f(15.5, Fam::Medium), lk().text, 0.0, Some(tw));
        let sub = [a.kind.as_str(), a.artist.as_str(), a.year.as_str()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" · ");
        text(&p, pos2(tx, r.center().y + 3.0), Align2::LEFT_TOP, &sub, f(13.0, Fam::Body), lk().muted, 0.0, Some(tw));
        chevron(&p, pos2(r.right() - M - 6.0, r.center().y), 12.0, "right", lk().dim);
        if resp.clicked() {
            app.suggest.open = false;
            ui.ctx().memory_mut(|m| m.request_focus(Id::NULL));
            app.open_album(a.clone());
        }
    }
}

fn album_m(app: &mut App, ui: &mut Ui, a: AlbumView) {
    back_row(app, ui, "");
    let w = ui.available_width();
    let side = (w - 2.0 * M).min(250.0);
    let (r, _) = ui.allocate_exact_size(vec2(w, side + 10.0), Sense::hover());
    let p = ui.painter().clone();
    rcover(app, &p, Rect::from_center_size(pos2(r.center().x, r.top() + side / 2.0), vec2(side, side)), &a.album.browse_id, || a.album.cover_url(), 14);
    let title_s = if a.album.title.is_empty() { "Album" } else { &a.album.title };
    let g = th::layout_wrap(&p, title_s, f(24.0, Fam::Display), lk().text, -0.8, w - 2.0 * M, 2, Some(26.0));
    let (tr, _) = ui.allocate_exact_size(vec2(w, g.size().y + 14.0), Sense::hover());
    p.galley(pos2(tr.center().x - g.size().x / 2.0, tr.top() + 10.0), g, lk().text);
    let (ar, _) = ui.allocate_exact_size(vec2(w, 44.0), Sense::hover());
    let at = text(&p, pos2(ar.center().x, ar.top() + 4.0), Align2::CENTER_TOP, &a.album.artist, f(15.0, Fam::Medium), accent(), 0.0, Some(w - 2.0 * M));
    if click(ui, at.expand(6.0), "m-album-artist").clicked() && !a.album.artist.is_empty() {
        let q = a.album.artist.clone();
        app.query = q.clone();
        app.start_search(&q);
    }
    let total: u64 = a.tracks.iter().filter_map(|t| t.duration_secs).sum();
    let meta = [a.album.kind.clone(), a.album.year.clone(), if a.tracks.is_empty() { String::new() } else { format!("{} songs · {}", a.tracks.len(), fmt_clock(total)) }]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    text(&p, pos2(ar.center().x, ar.top() + 26.0), Align2::CENTER_TOP, &meta, f(12.5, Fam::Body), lk().muted, 0.0, Some(w - 2.0 * M));
    play_shuffle(app, ui, &a.tracks, "m-album");
    if a.loading {
        empty_state(ui, "Loading songs…", "");
    } else if let Some(e) = &a.error {
        empty_state(ui, "Couldn't load this album", e);
    }
    rows(app, ui, &a.tracks, "m-album-rows", 0);
}

fn library_m(app: &mut App, ui: &mut Ui) {
    let tr = title(ui, "Library");
    // import from Spotify, top right
    let p = ui.painter().clone();
    let ib = Rect::from_min_size(pos2(tr.right() - M - 92.0, tr.bottom() - 42.0), vec2(92.0, 36.0));
    let iresp = click(ui, ib, "m-lib-import");
    p.rect_filled(ib, CornerRadius::same(18), lk().card);
    text(&p, ib.center(), Align2::CENTER_CENTER, "+ Import", f(13.5, Fam::Medium), lk().text, 0.0, None);
    if iresp.clicked() {
        app.go(View::Import);
        return;
    }

    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 56.0), Sense::hover());
    let seg = Rect::from_min_size(pos2(r.left() + M, r.top() + 8.0), vec2(w - 2.0 * M, 40.0));
    let sel = match app.view {
        View::Downloads => 1,
        View::History => 2,
        _ => 0,
    };
    let liked_n = app.lib.liked.len();
    let dl_n = app.lib.downloads.len();
    let a = format!("Liked {liked_n}");
    let b = format!("Downloads {dl_n}");
    if let Some(i) = segmented(ui, &p, seg, &[&a, &b, "Recent"], sel, "m-seg-lib") {
        if i != sel {
            // switching inside Library doesn't add back steps
            app.view = match i {
                1 => View::Downloads,
                2 => View::History,
                _ => View::Liked,
            };
            app.on_enter_view();
        }
    }
    match app.view {
        View::Downloads => {
            let list: Vec<Track> = app.lib.downloads.iter().map(|d| d.track.clone()).collect();
            if list.is_empty() {
                empty_state(ui, "No downloads yet", "Tap ⋯ on a song and choose Download to play it without internet.");
            }
            play_shuffle(app, ui, &list, "m-dl");
            rows(app, ui, &list, "m-dl-rows", 1);
        }
        View::History => {
            let list = app.lib.history.clone();
            if list.is_empty() {
                empty_state(ui, "Nothing played yet", "Songs you play show up here.");
            }
            rows(app, ui, &list, "m-hist-rows", 0);
        }
        _ => {
            let list = app.lib.liked.clone();
            if list.is_empty() {
                empty_state(ui, "No liked songs yet", "Tap ♡ on a song to keep it here, or import your Spotify likes.");
            }
            play_shuffle(app, ui, &list, "m-liked");
            rows(app, ui, &list, "m-liked-rows", 0);
        }
    }
}

/// Recent playback problems, so a phone can show what went wrong.
fn playback_log(ui: &mut Ui) {
    let lines = crate::diag::recent();
    if lines.is_empty() {
        return;
    }
    section(ui, "Playback log", "why songs couldn't play, newest last", None);
    let w = ui.available_width();
    let p = ui.painter().clone();
    for l in lines.iter().rev().take(12).rev() {
        let g = th::layout_wrap(&p, l, f(11.5, Fam::Mono), lk().muted, 0.0, w - 2.0 * M, 6, None);
        let (r, _) = ui.allocate_exact_size(vec2(w, g.size().y + 8.0), Sense::hover());
        p.galley(pos2(r.left() + M, r.top() + 4.0), g, lk().muted);
    }
}

// ---------- the full-screen player ----------

/// Let go of the player after dragging it: open or close depending on
/// where it is and how fast it was moving.
fn release_np(app: &mut App, ctx: &egui::Context, screen_h: f32, was_open: bool) {
    let px: f32 = ctx.data(|d| d.get_temp::<Option<f32>>(np_drag_id()).flatten()).unwrap_or(if was_open { 0.0 } else { screen_h });
    ctx.data_mut(|d| d.insert_temp::<Option<f32>>(np_drag_id(), None));
    let x = px / screen_h;
    let v = ctx.input(|i| i.pointer.velocity().y) / screen_h;
    let open = if v.abs() > 0.8 { v < 0.0 } else if was_open { x < 0.22 } else { x < 0.78 };
    if open != app.now_view {
        buzz(app, "tick");
    }
    app.now_view = open;
    spring_set(ctx, np_spring(), x.clamp(-0.2, 1.0), v.clamp(-8.0, 8.0));
}

/// A heart drawn as a shape (so it can grow and shrink smoothly).
fn heart_v(p: &egui::Painter, c: Pos2, size: f32, filled: bool, col: Color32) {
    let n = 40;
    let k = size / 34.0;
    let pts: Vec<Pos2> = (0..n)
        .map(|i| {
            let t = i as f32 / n as f32 * std::f32::consts::TAU;
            let x = 16.0 * t.sin().powi(3);
            let y = 13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos();
            c + vec2(x * k, -(y + 2.0) * k)
        })
        .collect();
    if filled {
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(c + vec2(0.0, -1.0 * k), col);
        for q in &pts {
            mesh.colored_vertex(*q, col);
        }
        for i in 0..n {
            mesh.add_triangle(0, 1 + i as u32, 1 + ((i + 1) % n) as u32);
        }
        p.add(Shape::mesh(mesh));
    }
    p.add(Shape::closed_line(pts, Stroke::new(1.8, col)));
}

/// Two arrows pointing out to the corners (open full screen).
fn icon_expand(p: &egui::Painter, c: Pos2, s: f32, col: Color32) {
    let st = Stroke::new(1.7, col);
    for d in [vec2(1.0, -1.0), vec2(-1.0, 1.0)] {
        let tip = c + d * s;
        p.line_segment([c + d * (s * 0.25), tip], st);
        p.line_segment([tip, tip - vec2(d.x * s * 0.75, 0.0)], st);
        p.line_segment([tip, tip - vec2(0.0, d.y * s * 0.75)], st);
    }
}

/// "Jump 10 seconds" button: a round arrow with 10 in it.
fn icon_jump(p: &egui::Painter, c: Pos2, r: f32, forward: bool, col: Color32) {
    let dir = if forward { 1.0 } else { -1.0 };
    // an arc from the top round to the side, with an arrow head at the top
    let a0 = -std::f32::consts::FRAC_PI_2 + dir * 0.45;
    let pts: Vec<Pos2> = (0..=24)
        .map(|i| {
            let a = a0 + dir * (i as f32 / 24.0) * 5.2;
            c + vec2(a.cos(), a.sin()) * r
        })
        .collect();
    p.add(Shape::line(pts, Stroke::new(1.8, col)));
    let tip = c + vec2(a0.cos(), a0.sin()) * r;
    let back = vec2(-dir, 0.0) * 5.0;
    p.add(Shape::line(vec![tip + back + vec2(0.0, -4.0), tip, tip + back + vec2(0.0, 4.0)], Stroke::new(1.8, col)));
    text(p, c + vec2(0.0, 0.5), Align2::CENTER_CENTER, "10", f(10.5, Fam::MonoMed), col, 0.0, None);
}

/// The phone's control row: −10 s, previous, play, next, +10 s.
fn m_controls(app: &mut App, ui: &Ui, p: &egui::Painter, cx: f32, cy: f32, width: f32) {
    let play_d = 72.0;
    let step = (width / 2.0 - play_d / 2.0) / 2.0;
    let ctx = ui.ctx().clone();
    let items: [(f32, &str); 5] = [(-2.0, "back10"), (-1.0, "prev"), (0.0, "play"), (1.0, "next"), (2.0, "fwd10")];
    for (k, what) in items {
        let c = pos2(cx + k * step + if k < 0.0 { 6.0 } else if k > 0.0 { -6.0 } else { 0.0 }, cy);
        let d = if what == "play" { play_d } else { 54.0 };
        let resp = click(ui, Rect::from_center_size(c, vec2(d, d)), ("m-ctl", what));
        let press = motion::press(ui, &resp);
        let col = lk().text.gamma_multiply(if what == "play" { 1.0 } else { 0.92 });
        match what {
            "play" => {
                let rad = play_d / 2.0 * (1.0 - 0.06 * press);
                p.circle_filled(c, rad, lk().text);
                let fg = lk().bg.lerp_to_gamma(Color32::BLACK, 0.4);
                let paused = app.is_paused() || app.state != State::Playing;
                if app.state == State::Loading || app.resuming.is_some() {
                    // a small spinning arc
                    let t = ctx.input(|i| i.time) as f32 * 5.0;
                    let pts: Vec<Pos2> = (0..=16).map(|i| {
                        let a = t + i as f32 / 16.0 * 4.2;
                        c + vec2(a.cos(), a.sin()) * 13.0
                    }).collect();
                    p.add(Shape::line(pts, Stroke::new(3.0, fg)));
                    ctx.request_repaint();
                } else if paused {
                    icon_play(p, c + vec2(3.0, 0.0), 24.0 * (1.0 - 0.06 * press), fg);
                } else {
                    icon_pause(p, c, 22.0 * (1.0 - 0.06 * press), fg);
                }
            }
            "prev" | "next" => icon_skip(p, c, 22.0 * (1.0 - 0.1 * press), col, what == "next"),
            _ => {
                if press > 0.01 {
                    p.circle_filled(c, 24.0, Color32::from_white_alpha((press * 22.0) as u8));
                }
                icon_jump(p, c, 14.0, what == "fwd10", col);
            }
        }
        if resp.clicked() {
            buzz(app, "tap");
            match what {
                "back10" => app.seek_by(-10.0),
                "fwd10" => app.seek_by(10.0),
                "prev" => app.prev(),
                "next" => app.next(),
                _ => app.toggle_pause(),
            }
        }
    }
}

/// Where the open panel grew from (the card that was tapped).
fn panel_from_id() -> Id {
    Id::unique("m-panel-from")
}

/// Open a card full screen (lyrics, up next or more like this): it grows
/// out of the card `from`.
fn open_panel(app: &mut App, ctx: &egui::Context, tab: NpTab, t: &Track, from: Rect) {
    ctx.data_mut(|d| d.insert_temp(panel_from_id(), from));
    app.np_tab = tab;
    match tab {
        NpTab::Lyrics => {
            app.lyrics_scrolled = None;
            app.ensure_lyrics();
        }
        NpTab::Similar => app.load_similar(t),
        NpTab::Queue => {}
    }
    ctx.data_mut(|d| d.insert_temp(panel_id(), true));
}

/// The lyrics card under the player (like Spotify's): a few lines around
/// the one being sung, in the song's colour. Returns its height.
fn lyrics_card(app: &mut App, ui: &Ui, p: &egui::Painter, x: f32, y: f32, w: f32, tint: Color32, t: &Track) -> f32 {
    use crate::lyrics::Lyrics;
    app.ensure_lyrics();
    let has = matches!(app.lyrics.get(&t.id), Some(LyricsState::Done(Lyrics::Synced { .. } | Lyrics::Plain { .. })));
    let h = if has { 360.0 } else { 118.0 };
    let r = Rect::from_min_size(pos2(x, y), vec2(w, h));
    let card = tint.lerp_to_gamma(Color32::BLACK, 0.25);
    let resp = click(ui, r, "m-lyr-card");
    let press = motion::press(ui, &resp);
    let rr = motion::pressed_rect(r, press * 0.5);
    p.rect_filled(rr, CornerRadius::same(20), card);
    text(p, rr.min + vec2(20.0, 20.0), Align2::LEFT_TOP, "Lyrics", f(17.0, Fam::Medium), Color32::WHITE, 0.0, None);
    // expand button
    let ex = Rect::from_center_size(pos2(rr.right() - 34.0, rr.top() + 31.0), vec2(56.0, 30.0));
    let exr = click(ui, ex, "m-lyr-expand");
    p.rect_filled(ex, CornerRadius::same(15), Color32::from_black_alpha(60));
    icon_expand(p, ex.center(), 6.0, Color32::WHITE);
    if resp.clicked() || exr.clicked() {
        buzz(app, "tap");
        open_panel(app, &ui.ctx().clone(), NpTab::Lyrics, t, r);
    }
    let body = Rect::from_min_max(rr.min + vec2(20.0, 60.0), rr.max - vec2(20.0, 18.0));
    let pc = p.with_clip_rect(body.intersect(p.clip_rect()));
    let state = app.lyrics.get(&t.id);
    let msg = |m: &str| {
        text(&pc, body.min + vec2(0.0, 6.0), Align2::LEFT_TOP, m, f(18.0, Fam::Medium), Color32::from_white_alpha(170), 0.0, Some(body.width()));
    };
    match state {
        None | Some(LyricsState::Loading) => msg("Looking for lyrics…"),
        Some(LyricsState::Done(Lyrics::None)) => msg("No lyrics for this one."),
        Some(LyricsState::Done(Lyrics::Plain { lines, .. })) => {
            let mut yy = body.top();
            for l in lines.iter().take(12) {
                let g = th::layout_wrap(&pc, l, f(19.0, Fam::Medium), Color32::WHITE, 0.0, body.width(), 2, None);
                let gh = g.size().y;
                pc.galley(pos2(body.left(), yy), g, Color32::WHITE);
                yy += gh + 8.0;
            }
        }
        Some(LyricsState::Done(Lyrics::Synced { lines, .. })) => {
            let now = app.position() + Duration::from_millis(120);
            let cur = lines.iter().rposition(|l| l.start <= now);
            // keep the line being sung in the upper third, sliding smoothly
            let first = cur.unwrap_or(0).saturating_sub(1);
            let mut yy = body.top();
            let mut cur_y = None;
            let mut galleys = Vec::new();
            for (k, l) in lines.iter().enumerate().skip(first.saturating_sub(2)).take(14) {
                let txt = if l.text.trim().is_empty() { "♪" } else { l.text.trim() };
                let sung = cur.is_some_and(|c| k < c);
                let col = if Some(k) == cur { Color32::WHITE } else if sung { Color32::from_white_alpha(150) } else { Color32::from_black_alpha(170) };
                let g = th::layout_wrap(&pc, txt, f(21.0, Fam::Display), col, -0.3, body.width(), 3, Some(25.0));
                if k == first {
                    cur_y = Some(yy);
                }
                let gh = g.size().y;
                galleys.push((yy, g, col));
                yy += gh + 10.0;
            }
            let target = cur_y.map(|y| y - body.top()).unwrap_or(0.0);
            let off = spring(ui.ctx(), Id::unique(("m-lyr-off", &t.id)), target, 0.55, 1.0);
            for (gy, g, col) in galleys {
                pc.galley(pos2(body.left(), gy - off), g, col);
            }
            ui.ctx().request_repaint_after(Duration::from_millis(120));
        }
    }
    h
}

/// A small card with a few songs (up next / more like this). Returns its height.
fn list_card(app: &mut App, ui: &Ui, p: &egui::Painter, x: f32, y: f32, w: f32, title_s: &str, tracks: &[Track], empty: &str, tab: NpTab, t: &Track, queue_start: Option<usize>) -> f32 {
    let n = tracks.len().min(4);
    let row = 60.0;
    let h = 64.0 + if n == 0 { 40.0 } else { n as f32 * row } + 12.0;
    let r = Rect::from_min_size(pos2(x, y), vec2(w, h));
    p.rect_filled(r, CornerRadius::same(20), Color32::from_white_alpha(14));
    text(p, r.min + vec2(20.0, 22.0), Align2::LEFT_TOP, title_s, f(17.0, Fam::Medium), lk().text, 0.0, None);
    let all = Rect::from_min_size(pos2(r.right() - 96.0, r.top() + 12.0), vec2(84.0, 40.0));
    if click(ui, all, ("m-card-all", title_s)).clicked() {
        buzz(app, "tap");
        open_panel(app, &ui.ctx().clone(), tab, t, r);
    }
    text(p, pos2(all.right() - 8.0, all.center().y), Align2::RIGHT_CENTER, "See all", f(13.5, Fam::Medium), lk().muted, 0.0, None);
    if n == 0 {
        text(p, r.min + vec2(20.0, 62.0), Align2::LEFT_TOP, empty, f(14.0, Fam::Body), lk().muted, 0.0, Some(w - 40.0));
    }
    for (k, tr) in tracks.iter().take(n).enumerate() {
        let rr = Rect::from_min_size(pos2(r.left() + 8.0, r.top() + 62.0 + k as f32 * row), vec2(w - 16.0, row));
        let resp = click(ui, rr, ("m-card-row", title_s, k));
        let press = motion::press(ui, &resp);
        if press > 0.01 {
            p.rect_filled(rr, CornerRadius::same(12), Color32::from_white_alpha((press * 14.0) as u8));
        }
        let cv = Rect::from_min_size(pos2(rr.left() + 12.0, rr.top() + 8.0), vec2(44.0, 44.0));
        rcover(app, p, cv, &tr.id, || tr.cover_url(), 8);
        let tx = cv.right() + 12.0;
        let tw = rr.right() - 12.0 - tx;
        text(p, pos2(tx, rr.center().y - 1.0), Align2::LEFT_BOTTOM, &tr.title, f(14.5, Fam::Medium), lk().text, 0.0, Some(tw));
        text(p, pos2(tx, rr.center().y + 3.0), Align2::LEFT_TOP, &tr.artist, f(12.5, Fam::Body), lk().muted, 0.0, Some(tw));
        if resp.clicked() {
            buzz(app, "tap");
            match queue_start {
                Some(s0) => app.play_at(app.queue.clone(), s0 + k),
                None => app.play_at(tracks.to_vec(), k),
            }
        }
        if resp.long_touched() {
            buzz(app, "strong");
            open_sheet(ui, Sheet { track: tr.clone(), idx: queue_start.map(|s0| s0 + k).unwrap_or(k), kind: if queue_start.is_some() { 2 } else { 0 } });
        }
    }
    h
}

fn now_playing_m(app: &mut App, ui: &mut Ui, r: Rect, top: f32, bottom: f32, h: f32, screen_h: f32) {
    let Some(t) = app.now.clone() else { return };
    let ctx = ui.ctx().clone();
    let (full, _) = ui.allocate_exact_size(r.size(), Sense::click());
    let p = ui.painter().clone();
    let pal = th::palette_for(&t.id);
    let c = app.art.get(&t.id, || t.cover_url());
    let tint = match (&c, art::tone()) {
        (_, Some(_)) => accent().lerp_to_gamma(Color32::BLACK, 0.35),
        (Some(c), None) if art::full_colour() => c.tile_colour(),
        _ => pal.bg,
    };
    // background: the song's colour drifting over the page colour; the top
    // corners round off as the player is pulled down
    let corner = (h.max(0.0) * 260.0).clamp(0.0, 28.0) as u8;
    let bg = lk().bg;
    p.rect_filled(full, CornerRadius { nw: corner, ne: corner, sw: 0, se: 0 }, bg);
    {
        let p2 = p.with_clip_rect(full.shrink2(vec2(0.0, corner as f32 * 0.3)).intersect(ui.clip_rect()));
        motion::vgradient(&p2, Rect::from_min_max(full.min + vec2(0.0, corner as f32), pos2(full.right(), full.top() + full.height() * 0.7)), tint.lerp_to_gamma(bg, 0.3), bg);
        let colours = [tint, tint.lerp_to_gamma(Color32::WHITE, 0.25), tint.lerp_to_gamma(Color32::BLACK, 0.3)];
        motion::ambient(&ctx, &p2, full, colours, 0.9);
    }
    if corner > 0 {
        p.rect_filled(Rect::from_center_size(pos2(full.center().x, full.top() + 8.0), vec2(38.0, 4.0)), CornerRadius::same(2), Color32::from_white_alpha(70));
    }

    // ---- scrolling + dragging ----
    // One drag does three things: down at the top closes the player,
    // up/down scrolls to the lyrics and songs below, sideways on the cover
    // changes the song. Letting go keeps the finger's speed.
    let scroll_id = Id::unique("m-np-scroll");
    let vel_id = Id::unique("m-np-scroll-v");
    let max_id = Id::unique("m-np-scroll-max");
    let axis_id = Id::unique("m-np-axis");
    let hdrag_id = Id::unique("m-np-hdrag");
    let max_scroll: f32 = ctx.data(|d| d.get_temp(max_id)).unwrap_or(0.0);
    let mut sc: f32 = ctx.data(|d| d.get_temp(scroll_id)).unwrap_or(0.0);
    let mut sv: f32 = ctx.data(|d| d.get_temp(vel_id)).unwrap_or(0.0);
    let cov_zone: Rect = ctx.data(|d| d.get_temp(Id::unique("m-np-covzone"))).unwrap_or(Rect::NOTHING);
    let panel_up: bool = ctx.data(|d| d.get_temp(panel_id()).unwrap_or(false));
    // (with a card open full screen, it takes the gestures instead)
    let sresp = ui.interact(full, ui.scope_id().with("m-np-swipe"), if panel_up { Sense::hover() } else { Sense::drag() });
    if sresp.drag_started() {
        ctx.data_mut(|d| d.insert_temp::<u8>(axis_id, 0));
        sv = 0.0;
    }
    let mut dragging_v = false;
    if sresp.dragged() {
        let d = sresp.drag_delta();
        let mut axis: u8 = ctx.data(|dd| dd.get_temp(axis_id)).unwrap_or(0);
        if axis == 0 {
            let (tot, origin) = ctx.input(|i| (i.pointer.press_origin().zip(i.pointer.latest_pos()).map(|(a, b)| b - a).unwrap_or(d), i.pointer.press_origin()));
            if tot.length() > 8.0 {
                let on_cover = origin.is_some_and(|o| cov_zone.contains(o));
                axis = if on_cover && tot.x.abs() > tot.y.abs() * 1.2 {
                    2
                } else if sc <= 0.5 && tot.y > 0.0 {
                    1 // pull down at the top: close
                } else {
                    3 // scroll
                };
                ctx.data_mut(|dd| dd.insert_temp(axis_id, axis));
            }
        }
        match axis {
            1 => {
                let cur: f32 = ctx.data(|dd| dd.get_temp::<Option<f32>>(np_drag_id()).flatten()).unwrap_or(h * screen_h);
                ctx.data_mut(|dd| dd.insert_temp(np_drag_id(), Some((cur + d.y).max(0.0))));
            }
            2 => {
                let cur = spring(&ctx, hdrag_id, 0.0, 0.3, 0.8);
                spring_set(&ctx, hdrag_id, cur + d.x, 0.0);
            }
            3 => {
                dragging_v = true;
                // past the ends it gets heavier
                let resist = if sc < 0.0 || sc > max_scroll { 0.4 } else { 1.0 };
                sc -= d.y * resist;
            }
            _ => {}
        }
    }
    if sresp.drag_stopped() {
        let axis: u8 = ctx.data(|dd| dd.get_temp(axis_id)).unwrap_or(0);
        match axis {
            1 => release_np(app, &ctx, screen_h, true),
            2 => {
                let off = spring(&ctx, hdrag_id, 0.0, 0.3, 0.8);
                let v = ctx.input(|i| i.pointer.velocity().x);
                if off < -90.0 || v < -700.0 {
                    buzz(app, "tick");
                    app.next();
                    spring_set(&ctx, hdrag_id, full.width() * 0.6, v);
                } else if off > 90.0 || v > 700.0 {
                    buzz(app, "tick");
                    app.prev();
                    spring_set(&ctx, hdrag_id, -full.width() * 0.6, v);
                } else {
                    spring_set(&ctx, hdrag_id, off, v);
                }
            }
            3 => sv = -ctx.input(|i| i.pointer.velocity().y).clamp(-6000.0, 6000.0),
            _ => {}
        }
    }
    // mouse wheel (desktop testing)
    if !panel_up && (sresp.hovered() || ui.rect_contains_pointer(full)) {
        let wheel = ctx.input(|i| i.smooth_scroll_delta.y);
        if wheel != 0.0 {
            sc -= wheel;
        }
    }
    if !dragging_v {
        let dt = ctx.input(|i| i.stable_dt).min(1.0 / 20.0);
        // momentum: slows down like iOS lists
        if sv.abs() > 4.0 {
            sc += sv * dt;
            sv *= (-2.6 * dt).exp();
            if sc < 0.0 || sc > max_scroll {
                sv *= (-18.0 * dt).exp();
            }
            ctx.request_repaint();
        } else {
            sv = 0.0;
        }
        // bounce back from past the ends
        let edge = if sc < 0.0 { Some(0.0) } else if sc > max_scroll { Some(max_scroll) } else { None };
        if let Some(e) = edge {
            if sv.abs() < 300.0 {
                sc = e + (sc - e) * (-14.0 * dt).exp();
                if (sc - e).abs() < 0.5 {
                    sc = e;
                }
                sv = 0.0;
                ctx.request_repaint();
            }
        }
    }
    // a new song starts at the top
    let song_id = Id::unique("m-np-song");
    if ctx.data(|d| d.get_temp::<String>(song_id)).as_deref() != Some(&t.id) {
        ctx.data_mut(|d| d.insert_temp(song_id, t.id.clone()));
        if h > 0.5 {
            sc = 0.0;
            sv = 0.0;
        }
    }
    ctx.data_mut(|d| {
        d.insert_temp(scroll_id, sc);
        d.insert_temp(vel_id, sv);
    });
    let dy = -sc;
    let hoff = spring(&ctx, hdrag_id, 0.0, 0.38, 0.82);

    let w = full.width();
    let x0 = full.left() + 24.0;
    let inner = w - 48.0;

    // top row: close, label, more
    let ty = full.top() + top + 30.0 + dy;
    let close = Rect::from_center_size(pos2(full.left() + 30.0, ty), vec2(48.0, 48.0));
    let cresp = click(ui, close, "m-np-close");
    chevron(&p, close.center(), 18.0, "down", lk().text);
    if cresp.clicked() {
        app.now_view = false;
    }
    text(&p, pos2(full.center().x, ty - 8.0), Align2::CENTER_CENTER, "PLAYING FROM", f(10.0, Fam::MonoMed), lk().muted, 1.6, None);
    let from = t.album.clone().filter(|a| !a.is_empty()).unwrap_or_else(|| "your queue".into());
    text(&p, pos2(full.center().x, ty + 9.0), Align2::CENTER_CENTER, &from, f(13.0, Fam::Medium), lk().text, 0.0, Some(w - 140.0));
    let more = Rect::from_center_size(pos2(full.right() - 30.0, ty), vec2(48.0, 48.0));
    let mresp = click(ui, more, "m-np-more");
    dots(&p, more.center(), lk().text);
    if mresp.clicked() {
        buzz(app, "tap");
        open_sheet(ui, Sheet { track: t.clone(), idx: app.queue_pos, kind: 0 });
    }

    // The first screen: cover, title, seek bar, controls, with the top of
    // the lyrics card peeking out at the bottom.
    let peek = 74.0;
    let fold = full.top() + full.height() - bottom; // bottom of the first screen
    let below = 26.0 + 58.0 + 22.0 + 16.0 + 40.0 + 72.0 + 26.0 + 44.0; // title … shuffle row
    let side = inner.min(fold - (ty + 40.0 - dy) - below - peek - 24.0).max(140.0);
    let spare = (fold - peek - 24.0 - (ty - dy + 40.0) - side - below).max(0.0);
    let cov = Rect::from_center_size(pos2(full.center().x, ty + 40.0 + spare * 0.45 + side / 2.0), vec2(side, side));
    ctx.data_mut(|d| d.insert_temp(Id::unique("m-np-covzone"), cov.expand(10.0)));

    // the cover flies between the mini player and here; it grows when
    // playing and shrinks a little when paused; it follows a sideways swipe
    let rest = cov.translate(vec2(0.0, -h * screen_h));
    let mini: Option<Rect> = ctx.data(|d| d.get_temp(mini_cov_id()));
    let (hero, radius) = match mini {
        Some(m) if h > 0.002 => (motion::lerp_rect(m, rest, (1.0 - h).clamp(0.0, 1.0)), 8.0 + 6.0 * (1.0 - h).clamp(0.0, 1.0)),
        _ => (cov, 14.0),
    };
    let paused = app.is_paused() || app.state != State::Playing;
    let grow = spring(&ctx, Id::unique("m-np-grow"), if paused { 0.86 } else { 1.0 }, 0.5, 0.72);
    let hero = Rect::from_center_size(hero.center() + vec2(hoff, 0.0), hero.size() * grow);
    let fade_side = (1.0 - hoff.abs() / (w * 0.7)).clamp(0.2, 1.0);
    p.rect_filled(hero.translate(vec2(0.0, 10.0)).expand(4.0), CornerRadius::same(18), Color32::from_black_alpha((90.0 * grow * fade_side) as u8));
    rcover_at(app, &p, cov, hero, &t.id, || t.cover_url(), radius as u8);
    if fade_side < 1.0 {
        p.rect_filled(hero, CornerRadius::same(radius as u8), bg.gamma_multiply(1.0 - fade_side));
    }

    // title + like
    let mut y = cov.bottom() + 26.0 + spare * 0.2;
    let like_c = pos2(x0 + inner - 16.0, y + 14.0);
    let tg = th::layout_wrap(&p, &t.title, f(24.0, Fam::Display), lk().text, -0.6, inner - 50.0, 2, Some(26.0));
    let th_ = tg.size().y;
    p.galley(pos2(x0, y), tg, lk().text);
    y += th_ + 4.0;
    let ar = text(&p, pos2(x0, y), Align2::LEFT_TOP, &t.artist, f(16.0, Fam::Body), lk().muted, 0.0, Some(inner - 50.0));
    if click(ui, ar.expand(4.0), "m-np-artist").clicked() && !t.artist.is_empty() {
        let q = t.artist.clone();
        app.now_view = false;
        app.query = q.clone();
        app.start_search(&q);
    }
    let liked = app.lib.is_liked(&t.id);
    let lresp = click(ui, Rect::from_center_size(like_c, vec2(48.0, 48.0)), "m-np-like");
    let pop = spring(&ctx, Id::unique("m-np-like-pop"), if lresp.is_pointer_button_down_on() { 0.8 } else { 1.0 }, 0.3, 0.5);
    heart_v(&p, like_c, 26.0 * pop, liked, if liked { song_accent(app) } else { lk().text });
    if lresp.clicked() {
        buzz(app, if liked { "tap" } else { "strong" });
        spring_set(&ctx, Id::unique("m-np-like-pop"), 1.35, 0.0);
        app.toggle_like(&t);
    }
    y = ar.bottom() + 22.0;

    // seek bar
    seek_bar(app, ui, &p, Rect::from_min_size(pos2(x0, y), vec2(inner, 4.0)));
    y += 16.0;
    let pos = app.seek_drag.map(|s| s as u64).unwrap_or(app.position().as_secs());
    text(&p, pos2(x0, y), Align2::LEFT_TOP, &fmt_clock(pos), f(11.5, Fam::Mono), lk().muted, 0.0, None);
    let dur = app.duration.map(|d| fmt_clock(d.as_secs())).unwrap_or_else(|| "-:--".into());
    text(&p, pos2(x0 + inner, y), Align2::RIGHT_TOP, &dur, f(11.5, Fam::Mono), lk().muted, 0.0, None);
    y += 58.0;

    // controls: −10 s, previous, play, next, +10 s
    m_controls(app, ui, &p, full.center().x, y, inner);
    y += 36.0 + 26.0;

    // shuffle on the left, repeat on the right
    let on = song_accent(app);
    let sh = Rect::from_center_size(pos2(x0 + 14.0, y + 12.0), vec2(48.0, 44.0));
    let shr = click(ui, sh, "m-np-shuffle");
    super::icon_shuffle(&p, sh.center(), 18.0, if app.shuffle { on } else { lk().muted });
    if app.shuffle {
        p.circle_filled(sh.center() + vec2(0.0, 15.0), 2.0, on);
    }
    if shr.clicked() {
        buzz(app, "tick");
        app.toggle_shuffle();
    }
    let rp = Rect::from_center_size(pos2(x0 + inner - 14.0, y + 12.0), vec2(48.0, 44.0));
    let rpr = click(ui, rp, "m-np-repeat");
    super::icon_repeat(&p, rp.center(), 19.0, if app.repeat != Repeat::Off { on } else { lk().muted }, app.repeat == Repeat::One);
    if app.repeat != Repeat::Off {
        p.circle_filled(rp.center() + vec2(0.0, 15.0), 2.0, on);
    }
    if rpr.clicked() {
        buzz(app, "tick");
        app.cycle_repeat();
    }

    // ---- below the fold: lyrics, up next, more like this ----
    let mut cy = (fold + dy - peek).max(y + 44.0);
    cy += lyrics_card(app, ui, &p, x0, cy, inner, tint, &t) + 16.0;
    let start = app.queue_pos + 1;
    let next: Vec<Track> = app.queue.iter().skip(start).take(4).cloned().collect();
    let radio = if app.settings.autoplay_radio { "Similar songs play after this one." } else { "Nothing else in the queue." };
    cy += list_card(app, ui, &p, x0, cy, inner, "Up next", &next, radio, NpTab::Queue, &t, Some(start)) + 16.0;
    let similar = match app.similar.get(&t.id) {
        Some(Some(l)) => l.clone(),
        Some(None) => vec![],
        None => {
            app.load_similar(&t);
            vec![]
        }
    };
    cy += list_card(app, ui, &p, x0, cy, inner, "More like this", &similar, "Finding similar songs…", NpTab::Similar, &t, None) + 16.0;
    let content_h = cy - dy + bottom + 20.0 - full.top();
    ctx.data_mut(|d| d.insert_temp(max_id, (content_h - full.height()).max(0.0)));

    // the full-screen panel (expanded lyrics, queue, related)
    let open: bool = ctx.data(|d| d.get_temp(panel_id()).unwrap_or(false));
    let pdrag: Option<f32> = ctx.data(|d| d.get_temp::<Option<f32>>(Id::unique("m-panel-drag")).flatten());
    let pid = Id::unique("m-np-panel-spring");
    let k = match pdrag {
        Some(px) => {
            let k = (1.0 - px / full.height()).clamp(0.0, 1.0);
            spring_set(&ctx, pid, k, 0.0);
            k
        }
        None => spring(&ctx, pid, if open { 1.0 } else { 0.0 }, 0.42, 0.86),
    };
    if k > 0.001 {
        // the card grows to fill the screen (and shrinks back into it)
        let from: Rect = ctx.data(|d| d.get_temp(panel_from_id())).unwrap_or_else(|| Rect::from_min_size(pos2(full.left() + 24.0, full.bottom()), vec2(full.width() - 48.0, 120.0)));
        let kk = k.clamp(0.0, 1.06);
        ui.painter().rect_filled(full, CornerRadius::ZERO, Color32::from_black_alpha((kk.min(1.0) * 120.0) as u8));
        let pr = motion::lerp_rect(from, full, kk);
        np_panel(app, ui, pr, kk, top, bottom, &t, tint);
    }
}

fn seek_bar(app: &mut App, ui: &Ui, p: &egui::Painter, r: Rect) {
    let total = app.duration.map(|d| d.as_secs_f32()).unwrap_or(0.0).max(1.0);
    let playing = app.state == State::Playing;
    let resp = drag(ui, r.expand2(vec2(8.0, 16.0)), "m-seek");
    if (resp.dragged() || resp.is_pointer_button_down_on()) && playing {
        if let Some(pt) = resp.interact_pointer_pos() {
            app.seek_drag = Some(((pt.x - r.left()) / r.width()).clamp(0.0, 1.0) * total);
        }
    }
    if resp.drag_stopped() || resp.clicked() {
        if let Some(t) = app.seek_drag.take() {
            app.seek(Duration::from_secs_f32(t));
        }
    }
    let pos = app.seek_drag.unwrap_or(app.position().as_secs_f32()).clamp(0.0, total);
    let frac = if playing { pos / total } else { 0.0 };
    let buffered = app.buffered().clamp(frac, 1.0);
    p.rect_filled(r, CornerRadius::same(2), Color32::from_white_alpha(30));
    p.rect_filled(Rect::from_min_size(r.min, vec2(r.width() * buffered, r.height())), CornerRadius::same(2), Color32::from_white_alpha(55));
    p.rect_filled(Rect::from_min_size(r.min, vec2(r.width() * frac, r.height())), CornerRadius::same(2), lk().text);
    let knob = if app.seek_drag.is_some() { 9.0 } else { 6.5 };
    p.circle_filled(pos2(r.left() + r.width() * frac, r.center().y), knob, lk().text);
}

fn np_panel(app: &mut App, ui: &mut Ui, r: Rect, k: f32, top: f32, bottom: f32, t: &Track, tint: Color32) {
    let ctx = ui.ctx().clone();
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    let lyrics = app.np_tab == NpTab::Lyrics;
    let bg = if lyrics { tint.lerp_to_gamma(Color32::BLACK, 0.25) } else { lk().bg.lerp_to_gamma(Color32::WHITE, 0.055) };
    let radius = (20.0 * (1.0 - k.min(1.0)) + 0.5) as u8;
    p.rect_filled(r, CornerRadius::same(radius), bg);
    // the content shows once it has room
    let a = ((k - 0.4) / 0.5).clamp(0.0, 1.0);
    let ink = if lyrics { Color32::WHITE } else { lk().text };

    // header: title, the song, and a collapse button; drag it down to close
    let hy = r.top() + top * k.min(1.0) + 10.0;
    let head = Rect::from_min_max(pos2(r.left(), r.top()), pos2(r.right(), hy + 56.0));
    let drag_id = Id::unique("m-panel-drag");
    let hresp = ui.interact(head, ui.scope_id().with("m-panel-head"), Sense::drag());
    if hresp.dragged() {
        let cur: f32 = ctx.data(|d| d.get_temp::<Option<f32>>(drag_id).flatten()).unwrap_or(0.0);
        ctx.data_mut(|d| d.insert_temp(drag_id, Some((cur + hresp.drag_delta().y).max(0.0))));
    }
    if hresp.drag_stopped() {
        let px: f32 = ctx.data(|d| d.get_temp::<Option<f32>>(drag_id).flatten()).unwrap_or(0.0);
        ctx.data_mut(|d| d.insert_temp::<Option<f32>>(drag_id, None));
        let v = ctx.input(|i| i.pointer.velocity().y);
        let hgt = r.height().max(1.0);
        let close = if v.abs() > 500.0 { v > 0.0 } else { px > hgt * 0.2 };
        spring_set(&ctx, Id::unique("m-np-panel-spring"), 1.0 - px / hgt, -v / hgt);
        if close {
            buzz(app, "tick");
            ctx.data_mut(|d| d.insert_temp(panel_id(), false));
        }
    }
    let pa = p.clone();
    let title_s = match app.np_tab {
        NpTab::Lyrics => "Lyrics",
        NpTab::Queue => "Up next",
        NpTab::Similar => "More like this",
    };
    let fade = |c: Color32| c.gamma_multiply(a);
    pa.rect_filled(Rect::from_center_size(pos2(r.center().x, hy), vec2(36.0, 4.0)), CornerRadius::same(2), fade(ink.gamma_multiply(0.35)));
    text(&pa, pos2(r.left() + 22.0, hy + 14.0), Align2::LEFT_TOP, title_s, f(20.0, Fam::Display), fade(ink), -0.4, None);
    text(&pa, pos2(r.left() + 22.0, hy + 40.0), Align2::LEFT_TOP, &format!("{} · {}", t.title, t.artist), f(12.5, Fam::Body), fade(ink.gamma_multiply(0.7)), 0.0, Some(r.width() - 100.0));
    let cb = Rect::from_center_size(pos2(r.right() - 36.0, hy + 32.0), vec2(44.0, 44.0));
    let cresp = click(ui, cb, "m-panel-collapse");
    let press = motion::press(ui, &cresp);
    pa.circle_filled(cb.center(), 20.0 * (1.0 - 0.08 * press), fade(Color32::from_black_alpha(70)));
    chevron(&pa, cb.center() + vec2(0.0, 1.0), 12.0, "down", fade(ink));
    if cresp.clicked() && a > 0.5 {
        buzz(app, "tap");
        ctx.data_mut(|d| d.insert_temp(panel_id(), false));
    }

    let body = Rect::from_min_max(pos2(r.left(), hy + 66.0), pos2(r.right(), r.bottom() - bottom));
    if a <= 0.0 || body.height() < 40.0 {
        return;
    }
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body).layout(egui::Layout::top_down(egui::Align::Min)));
    child.set_clip_rect(body.intersect(ui.clip_rect()));
    child.set_opacity(a);
    let ui = &mut child;
    match app.np_tab {
        NpTab::Lyrics => {
            let lr = Rect::from_min_max(pos2(body.left() + 22.0, body.top() + 30.0), pos2(body.right() - 22.0, body.bottom() - 8.0));
            lyrics_panel(app, ui, lr);
        }
        NpTab::Queue => {
            let queue = app.queue.clone();
            let start = app.queue_pos + 1;
            egui::ScrollArea::vertical().id_salt("m-panel-queue").auto_shrink(false).show(ui, |ui| {
                if start >= queue.len() {
                    empty_state(ui, "End of the queue", if app.settings.autoplay_radio { "Similar songs will keep playing after this one." } else { "" });
                    return;
                }
                // rows of the rest of the queue, tapping plays from the queue
                let rest: Vec<Track> = queue[start..].to_vec();
                let w = ui.available_width();
                let (rr, _) = ui.allocate_exact_size(vec2(w, rest.len() as f32 * ROW_H), Sense::hover());
                let pp = ui.painter().clone();
                let clip = ui.clip_rect();
                for (k, tr) in rest.iter().enumerate() {
                    let row = Rect::from_min_size(pos2(rr.left(), rr.top() + k as f32 * ROW_H), vec2(w, ROW_H));
                    if !clip.intersects(row) {
                        continue;
                    }
                    let more = Rect::from_center_size(pos2(row.right() - M - 10.0, row.center().y), vec2(48.0, 48.0));
                    let resp = ui.interact(row, ui.scope_id().with(("m-q", start + k)), Sense::click());
                    let mresp = click(ui, more, ("m-q-more", start + k));
                    rcover(app, &pp, Rect::from_min_size(pos2(row.left() + M, row.top() + 10.0), vec2(48.0, 48.0)), &tr.id, || tr.cover_url(), 8);
                    let tx = row.left() + M + 62.0;
                    let tw = more.left() - tx;
                    text(&pp, pos2(tx, row.center().y - 1.0), Align2::LEFT_BOTTOM, &tr.title, f(15.0, Fam::Medium), lk().text, 0.0, Some(tw));
                    text(&pp, pos2(tx, row.center().y + 3.0), Align2::LEFT_TOP, &tr.artist, f(13.0, Fam::Body), lk().muted, 0.0, Some(tw));
                    dots(&pp, more.center(), lk().muted);
                    if mresp.clicked() || resp.long_touched() {
                        open_sheet(ui, Sheet { track: tr.clone(), idx: start + k, kind: 2 });
                    } else if resp.clicked() {
                        app.play_at(queue.clone(), start + k);
                    }
                }
            });
        }
        NpTab::Similar => {
            let list = match app.similar.get(&t.id) {
                Some(Some(l)) => l.clone(),
                Some(None) => vec![],
                None => {
                    app.load_similar(t);
                    vec![]
                }
            };
            let loading = !matches!(app.similar.get(&t.id), Some(Some(_)));
            egui::ScrollArea::vertical().id_salt("m-panel-similar").auto_shrink(false).show(ui, |ui| {
                if list.is_empty() {
                    empty_state(ui, if loading { "Finding similar songs…" } else { "No similar songs found" }, "");
                }
                rows(app, ui, &list, "m-similar", 0);
            });
        }
    }
}

// ---------- the action sheet ----------

fn action_sheet(app: &mut App, ui: &mut Ui, full: Rect, bottom: f32, s: Sheet) {
    let ctx = ui.ctx().clone();
    let close = |ctx: &egui::Context| ctx.data_mut(|d| d.insert_temp::<Option<Sheet>>(sheet_id(), None));
    let t = &s.track;
    let liked = app.lib.is_liked(&t.id);
    let local = app.lib.local_file(&t.id);
    let mut items: Vec<(&str, String)> = vec![("next", "Play next".into()), ("queue", "Add to queue".into())];
    if s.kind == 2 {
        items.push(("unqueue", "Remove from queue".into()));
    }
    items.push(("like", if liked { "Remove from liked".into() } else { "Like".into() }));
    match (&local, s.kind) {
        (Some(_), 1) => items.push(("delete", "Delete download".into())),
        (Some(_), _) => {}
        (None, _) if !t.id.starts_with("file:") => items.push(("download", "Download".into())),
        _ => {}
    }
    if t.album_id.is_some() || t.album.is_some() {
        items.push(("album", "Go to album".into()));
    }
    if !t.artist.is_empty() {
        items.push(("artist", format!("More by {}", t.artist)));
    }
    let row_h = 54.0;
    let h = 92.0 + items.len() as f32 * row_h + 12.0 + bottom;
    let k = ease(ctx.animate_bool_with_time(Id::unique("m-sheet-anim").with(&t.id), true, 0.2));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(full).layout(egui::Layout::top_down(egui::Align::Min)));
    child.set_clip_rect(full);
    {
        let ui = &mut child;
        let (scrim, resp) = ui.allocate_exact_size(full.size(), Sense::click());
        let p = ui.painter().clone();
        p.rect_filled(scrim, CornerRadius::ZERO, Color32::from_black_alpha((150.0 * k) as u8));
        let r = Rect::from_min_size(pos2(full.left(), full.bottom() - h * k), vec2(full.width(), h));
        sheet_bg(&p, r);
        p.rect_filled(Rect::from_center_size(pos2(r.center().x, r.top() + 10.0), vec2(40.0, 4.0)), CornerRadius::same(2), lk().dim);
        // which song
        let cov = Rect::from_min_size(pos2(r.left() + M, r.top() + 24.0), vec2(52.0, 52.0));
        rcover(app, &p, cov, &t.id, || t.cover_url(), 8);
        text(&p, pos2(cov.right() + 14.0, cov.center().y - 1.0), Align2::LEFT_BOTTOM, &t.title, f(16.0, Fam::Medium), lk().text, 0.0, Some(r.width() - 120.0));
        text(&p, pos2(cov.right() + 14.0, cov.center().y + 3.0), Align2::LEFT_TOP, &t.artist, f(13.5, Fam::Body), lk().muted, 0.0, Some(r.width() - 120.0));
        p.line_segment([pos2(r.left(), r.top() + 90.0), pos2(r.right(), r.top() + 90.0)], Stroke::new(1.0, lk().line));
        let mut chosen: Option<&str> = None;
        let mut inside = false;
        for (i, (key, name)) in items.iter().enumerate() {
            let row = Rect::from_min_size(pos2(r.left(), r.top() + 92.0 + i as f32 * row_h), vec2(r.width(), row_h));
            let rresp = click(ui, row, ("m-sheet-row", i));
            if rresp.is_pointer_button_down_on() {
                p.rect_filled(row, CornerRadius::ZERO, lk().card_hi);
            }
            let glyph = match *key {
                "next" => "↳",
                "queue" => "+",
                "unqueue" => "−",
                "like" => if liked { "♥" } else { "♡" },
                "download" => "↓",
                "delete" => "×",
                "album" => "◎",
                _ => "⌕",
            };
            text(&p, pos2(row.left() + M + 10.0, row.center().y), Align2::CENTER_CENTER, glyph, f(18.0, Fam::Body), lk().muted, 0.0, None);
            text(&p, pos2(row.left() + M + 36.0, row.center().y), Align2::LEFT_CENTER, name, f(15.5, Fam::Body), lk().text, 0.0, Some(r.width() - 90.0));
            if rresp.clicked() {
                chosen = Some(key);
            }
            if rresp.hovered() || rresp.is_pointer_button_down_on() {
                inside = true;
            }
        }
        let tapped_sheet = resp.clicked() && resp.interact_pointer_pos().is_some_and(|pt| r.contains(pt));
        if let Some(key) = chosen {
            close(&ctx);
            match key {
                "next" => app.play_next(t),
                "queue" => app.add_to_queue(t),
                "unqueue" => app.remove_from_queue(s.idx),
                "like" => app.toggle_like(t),
                "download" => app.download(t),
                "delete" => app.delete_download(t),
                "album" => {
                    app.now_view = false;
                    app.open_album_of(t);
                }
                _ => {
                    let q = t.artist.clone();
                    app.now_view = false;
                    app.query = q.clone();
                    app.start_search(&q);
                }
            }
        } else if resp.clicked() && !tapped_sheet && !inside {
            close(&ctx);
        }
    }
}

// ---------- settings ----------

/// A list to pick one value from, shown as a sheet.
#[derive(Clone)]
struct Picker {
    key: &'static str,
    title: String,
    options: Vec<String>,
    selected: usize,
}

fn picker_id() -> Id {
    Id::unique("m-picker")
}

fn open_picker(ui: &Ui, key: &'static str, title: &str, options: &[&str], selected: usize) {
    let p = Picker { key, title: title.into(), options: options.iter().map(|s| s.to_string()).collect(), selected };
    ui.ctx().data_mut(|d| d.insert_temp(picker_id(), Some(p)));
}

const FADES: [u32; 6] = [0, 2, 4, 6, 8, 12];
const SCALES: [f32; 4] = [0.85, 1.0, 1.15, 1.3];
const LYRIC_SIZES: [u32; 4] = [85, 100, 115, 130];

fn apply_pick(app: &mut App, key: &str, i: usize) {
    match key {
        "xfade" => app.settings.crossfade_secs = FADES[i.min(FADES.len() - 1)],
        "eq" => app.settings.eq_preset = i,
        "quality" => {
            app.settings.quality = if i == 0 { crate::settings::Quality::High } else { crate::settings::Quality::DataSaver };
            app.quality_changed();
        }
        "lsrc" => {
            app.settings.lyrics_source_idx = i;
            app.lyrics.clear();
        }
        "lsize" => app.settings.lyrics_size = LYRIC_SIZES[i.min(LYRIC_SIZES.len() - 1)],
        "scale" => app.settings.ui_scale = SCALES[i.min(SCALES.len() - 1)],
        _ => {}
    }
    app.settings_changed();
}

fn picker_sheet(app: &mut App, ui: &mut Ui, full: Rect, bottom: f32) {
    let ctx = ui.ctx().clone();
    let Some(pk) = ctx.data(|d| d.get_temp::<Option<Picker>>(picker_id()).flatten()) else { return };
    let close = |ctx: &egui::Context| ctx.data_mut(|d| d.insert_temp::<Option<Picker>>(picker_id(), None));
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::BrowserBack)) {
        close(&ctx);
        return;
    }
    let row_h = 52.0;
    let h = (64.0 + pk.options.len() as f32 * row_h + 12.0 + bottom).min(full.height() * 0.85);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(full).layout(egui::Layout::top_down(egui::Align::Min)));
    child.set_clip_rect(full);
    let ui = &mut child;
    let (scrim, resp) = ui.allocate_exact_size(full.size(), Sense::click());
    let p = ui.painter().clone();
    p.rect_filled(scrim, CornerRadius::ZERO, Color32::from_black_alpha(150));
    let r = Rect::from_min_size(pos2(full.left(), full.bottom() - h), vec2(full.width(), h));
    sheet_bg(&p, r);
    p.rect_filled(Rect::from_center_size(pos2(r.center().x, r.top() + 10.0), vec2(40.0, 4.0)), CornerRadius::same(2), lk().dim);
    text(&p, pos2(r.left() + M, r.top() + 40.0), Align2::LEFT_CENTER, &pk.title, f(17.0, Fam::Display), lk().text, -0.3, None);
    let mut picked = None;
    let mut on_sheet = false;
    for (i, o) in pk.options.iter().enumerate() {
        let row = Rect::from_min_size(pos2(r.left(), r.top() + 64.0 + i as f32 * row_h), vec2(r.width(), row_h));
        if row.top() > r.bottom() {
            break;
        }
        let rr = click(ui, row, ("m-pick", i));
        if rr.is_pointer_button_down_on() {
            p.rect_filled(row, CornerRadius::ZERO, lk().card_hi);
            on_sheet = true;
        }
        let sel = i == pk.selected;
        text(&p, pos2(row.left() + M, row.center().y), Align2::LEFT_CENTER, o, f(15.5, if sel { Fam::Medium } else { Fam::Body }), if sel { accent() } else { lk().text }, 0.0, Some(r.width() - 90.0));
        if sel {
            let c = pos2(row.right() - M - 8.0, row.center().y);
            p.add(Shape::line(vec![c + vec2(-7.0, 0.0), c + vec2(-2.0, 5.0), c + vec2(7.0, -6.0)], Stroke::new(2.2, accent())));
        }
        if rr.clicked() {
            picked = Some(i);
        }
    }
    if let Some(i) = picked {
        close(&ctx);
        apply_pick(app, pk.key, i);
    } else if resp.clicked() && !on_sheet && !resp.interact_pointer_pos().is_some_and(|pt| r.contains(pt)) {
        close(&ctx);
    }
}

/// An on/off switch.
fn switch(p: &egui::Painter, c: Pos2, on: bool) {
    let r = Rect::from_center_size(c, vec2(46.0, 28.0));
    p.rect_filled(r, CornerRadius::same(14), if on { accent() } else { lk().faint });
    let kx = if on { r.right() - 14.0 } else { r.left() + 14.0 };
    p.circle_filled(pos2(kx, c.y), 11.0, Color32::WHITE);
}

/// Grouped settings rows in a rounded card.
struct Group<'a> {
    ui: &'a mut Ui,
    p: egui::Painter,
    rows: Vec<Rect>,
    w: f32,
}

impl<'a> Group<'a> {
    fn new(ui: &'a mut Ui, heading: &str) -> Self {
        let w = ui.available_width();
        let (r, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
        let p = ui.painter().clone();
        text(&p, pos2(r.left() + M + 4.0, r.bottom() - 8.0), Align2::LEFT_BOTTOM, &heading.to_uppercase(), f(11.0, Fam::MonoMed), lk().muted, 1.8, None);
        Self { ui, p, rows: vec![], w }
    }

    /// A row: label (+ hint) on the left; returns its rect and response.
    fn row(&mut self, label_s: &str, hint: &str, key: &str) -> (Rect, Response) {
        self.row_c(label_s, hint, key, lk().text)
    }

    fn row_c(&mut self, label_s: &str, hint: &str, key: &str, label_col: Color32) -> (Rect, Response) {
        let h = if hint.is_empty() { 54.0 } else { 66.0 };
        let (r, _) = self.ui.allocate_exact_size(vec2(self.w, h), Sense::hover());
        let card = Rect::from_min_max(pos2(r.left() + M, r.top()), pos2(r.right() - M, r.bottom()));
        let resp = click(self.ui, card, ("m-set", key));
        self.rows.push(card);
        // card background drawn per row; rounded only at the group's ends (fixed in `end`)
        self.p.rect_filled(card, CornerRadius::ZERO, if resp.is_pointer_button_down_on() { lk().card_hi } else { lk().card });
        let tx = card.left() + 16.0;
        let tw = card.width() * 0.62;
        if hint.is_empty() {
            text(&self.p, pos2(tx, card.center().y), Align2::LEFT_CENTER, label_s, f(15.0, Fam::Body), label_col, 0.0, Some(tw));
        } else {
            text(&self.p, pos2(tx, card.center().y - 1.0), Align2::LEFT_BOTTOM, label_s, f(15.0, Fam::Body), label_col, 0.0, Some(tw));
            text(&self.p, pos2(tx, card.center().y + 3.0), Align2::LEFT_TOP, hint, f(12.5, Fam::Body), lk().muted, 0.0, Some(card.width() - 90.0));
        }
        (card, resp)
    }

    fn toggle(&mut self, label_s: &str, hint: &str, value: &mut bool, key: &str) -> bool {
        let (card, resp) = self.row(label_s, hint, key);
        switch(&self.p, pos2(card.right() - 38.0, card.center().y), *value);
        if resp.clicked() {
            *value = !*value;
            return true;
        }
        false
    }

    /// A row showing its current value; tapping opens a picker.
    fn choice(&mut self, label_s: &str, key: &'static str, options: &[&str], selected: usize) {
        let (card, resp) = self.row(label_s, "", key);
        chevron(&self.p, pos2(card.right() - 18.0, card.center().y), 11.0, "right", lk().dim);
        let v = options.get(selected).copied().unwrap_or("");
        text(&self.p, pos2(card.right() - 34.0, card.center().y), Align2::RIGHT_CENTER, v, f(14.5, Fam::Body), lk().muted, 0.0, Some(card.width() * 0.4));
        if resp.clicked() {
            open_picker(self.ui, key, label_s, options, selected);
        }
    }

    fn link(&mut self, label_s: &str, hint: &str, key: &str, danger: bool) -> bool {
        let (card, resp) = self.row_c(label_s, hint, key, if danger { th::RED } else { lk().text });
        if !danger {
            chevron(&self.p, pos2(card.right() - 18.0, card.center().y), 11.0, "right", lk().dim);
        }
        resp.clicked()
    }

    /// Round the card's corners and draw the lines between rows.
    fn end(self) {
        let (Some(first), Some(last)) = (self.rows.first(), self.rows.last()) else { return };
        let all = Rect::from_min_max(first.min, last.max);
        // corner caps: cover square corners with the page colour, then redraw round
        let r = 14.0;
        for (corner, sx, sy) in [(all.left_top(), 1.0, 1.0), (all.right_top(), -1.0, 1.0), (all.left_bottom(), 1.0, -1.0), (all.right_bottom(), -1.0, -1.0)] {
            let sq = Rect::from_two_pos(corner, corner + vec2(sx * r, sy * r));
            let mut mesh = egui::Mesh::default();
            // page-colour fill of the square minus the quarter circle
            let center = corner + vec2(sx * r, sy * r);
            let n = 8;
            let start = mesh.vertices.len() as u32;
            mesh.colored_vertex(corner, lk().bg);
            for k in 0..=n {
                let a = k as f32 / n as f32 * std::f32::consts::FRAC_PI_2;
                let pt = center + vec2(-sx * r * a.cos(), -sy * r * a.sin());
                mesh.colored_vertex(pt, lk().bg);
            }
            for k in 0..n {
                mesh.add_triangle(start, start + 1 + k, start + 2 + k);
            }
            let _ = sq;
            self.p.add(Shape::mesh(mesh));
        }
        for w in self.rows.windows(2) {
            let y = w[0].bottom();
            self.p.line_segment([pos2(w[0].left() + 16.0, y), pos2(w[0].right(), y)], Stroke::new(1.0, lk().line));
        }
        self.ui.add_space(8.0);
    }
}

fn settings_m(app: &mut App, ui: &mut Ui) {
    title(ui, "Settings");
    let mut changed = false;

    {
        let mut g = Group::new(ui, "Playback");
        let sel = FADES.iter().position(|v| *v == app.settings.crossfade_secs).unwrap_or(0);
        g.choice("Crossfade", "xfade", &["Off", "2 seconds", "4 seconds", "6 seconds", "8 seconds", "12 seconds"], sel);
        changed |= g.toggle("Even out volume", "Play every song at the same loudness", &mut app.settings.normalize, "norm");
        changed |= g.toggle("Skip silence", "Jump over long quiet gaps", &mut app.settings.skip_silence, "silence");
        let eq: Vec<&str> = crate::fx::EQ_PRESETS.iter().map(|(n, _)| *n).collect();
        g.choice("Equaliser", "eq", &eq, app.settings.eq_preset);
        let q = (app.settings.quality == crate::settings::Quality::DataSaver) as usize;
        g.choice("Audio quality", "quality", &["High", "Data saver"], q);
        changed |= g.toggle("Instant play", "Get likely songs ready in advance", &mut app.settings.preload, "preload");
        changed |= g.toggle("Autoplay", "Keep playing similar songs", &mut app.settings.autoplay_radio, "radio");
        if g.toggle("Remember shuffle", "", &mut app.settings.keep_shuffle, "keepshuf") {
            changed = true;
        }
        g.end();
    }
    if app.settings.keep_shuffle != app.lib.shuffle && app.settings.keep_shuffle {
        app.lib.shuffle = app.shuffle;
    }

    {
        let mut g = Group::new(ui, "Lyrics");
        let mut srcs = vec!["Best available"];
        srcs.extend(crate::lyrics::SOURCES.iter().copied());
        g.choice("Source", "lsrc", &srcs, app.settings.lyrics_source_idx);
        let sel = LYRIC_SIZES.iter().position(|v| *v == app.settings.lyrics_size).unwrap_or(1);
        g.choice("Text size", "lsize", &["Small", "Default", "Large", "Extra large"], sel);
        g.end();
    }

    // themes as little previews of themselves
    {
        let w = ui.available_width();
        let (hr, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
        text(ui.painter(), pos2(hr.left() + M + 4.0, hr.bottom() - 8.0), Align2::LEFT_BOTTOM, "THEME", f(11.0, Fam::MonoMed), lk().muted, 1.8, None);
        let mut looks = motion::LOOKS;
        looks[motion::COVER] = motion::cover_look(now_tint(app).or(Some(Color32::from_rgb(196, 110, 60))));
        let gap = 10.0;
        let per = 3usize;
        let tile = (w - 2.0 * M - gap * (per - 1) as f32) / per as f32;
        let th_h = tile * 1.3;
        let rows_n = looks.len().div_ceil(per);
        let (r, _) = ui.allocate_exact_size(vec2(w, rows_n as f32 * (th_h + 32.0)), Sense::hover());
        let p = ui.painter().clone();
        let (cid, url) = app.now.as_ref().map(|t| (t.id.clone(), t.cover_url())).unwrap_or_default();
        let cover = (!cid.is_empty()).then(|| app.art.get(&cid, || url)).flatten();
        let saved_tone = art::tone();
        for (k, l) in looks.iter().enumerate() {
            let c = Rect::from_min_size(pos2(r.left() + M + (k % per) as f32 * (tile + gap), r.top() + (k / per) as f32 * (th_h + 32.0)), vec2(tile, th_h));
            let resp = click(ui, Rect::from_min_max(c.min, c.max + vec2(0.0, 24.0)), ("m-theme", k));
            let press = motion::press(ui, &resp);
            let c0 = c;
            let c = motion::pressed_rect(c, press);
            let pc = p.with_clip_rect(c);
            pc.rect_filled(c, CornerRadius::same(14), l.bg);
            if l.bg2 != l.bg {
                motion::vgradient(&pc, c.shrink(2.0), l.bg, l.bg2);
            }
            if l.glow.a() > 0 {
                motion::glow(&pc, pos2(c.center().x, c.top()), c.width(), l.glow.gamma_multiply(0.3));
            }
            let acc = l.accent.unwrap_or_else(th::accent);
            // a tiny player: the song's cover in this theme's colours, two lines, a button
            let cv = Rect::from_min_size(c.min + vec2(10.0, 12.0), vec2(c.width() - 20.0, c.width() - 20.0));
            let pal = th::palette_for(if cid.is_empty() { "x" } else { &cid });
            let (tile_bg, ink) = match l.tone {
                Some((bg, _)) => (bg, pal.ink),
                None => (cover.as_ref().filter(|_| art::full_colour()).map(|c| c.tile_colour()).unwrap_or(pal.bg), pal.ink),
            };
            pc.rect_filled(cv, CornerRadius::same(8), tile_bg);
            art::set_tone(l.tone.map(|t| t.1));
            let cv0 = Rect::from_min_size(c0.min + vec2(10.0, 12.0), vec2(c0.width() - 20.0, c0.width() - 20.0));
            art::paint_scaled(&pc, cv0.shrink(5.0), cv.shrink(5.0), cover.as_deref(), if cid.is_empty() { 11 } else { art::hash(&cid) }, 16, ink, &Fam::Mono.family());
            pc.rect_filled(Rect::from_min_size(pos2(c.left() + 10.0, cv.bottom() + 8.0), vec2(c.width() * 0.55, 5.0)), CornerRadius::same(3), l.text);
            pc.rect_filled(Rect::from_min_size(pos2(c.left() + 10.0, cv.bottom() + 17.0), vec2(c.width() * 0.35, 4.0)), CornerRadius::same(2), l.muted);
            pc.circle_filled(pos2(c.right() - 16.0, cv.bottom() + 13.0), 7.0, acc);
            let active = app.settings.mobile_theme == k;
            if active {
                p.rect_stroke(c.expand(2.0), CornerRadius::same(16), Stroke::new(2.0, acc), StrokeKind::Outside);
            } else {
                p.rect_stroke(c, CornerRadius::same(14), Stroke::new(1.0, Color32::from_white_alpha(18)), StrokeKind::Inside);
            }
            text(&p, pos2(c.center().x, c.bottom() + 8.0), Align2::CENTER_TOP, l.name, f(12.5, Fam::Medium), if active { acc } else { lk().muted }, 0.0, Some(tile + gap));
            if resp.clicked() {
                buzz(app, "tick");
                app.settings.mobile_theme = k;
                changed = true;
            }
        }
        art::set_tone(saved_tone);
    }

    {
        let mut g = Group::new(ui, "Look");
        changed |= g.toggle("Motion", "Springy animations and moving colour", &mut app.settings.motion, "motion");
        if cfg!(target_os = "android") {
            changed |= g.toggle("Haptics", "A light tap under your finger", &mut app.settings.haptics, "haptics");
        }
        changed |= g.toggle("Charts on Home", "Top songs worldwide and in India", &mut app.settings.show_charts, "charts");
        if lk().tone.is_some() {
            changed |= g.toggle("Theme colours on covers", "Draw the ASCII covers in this theme's colours", &mut app.settings.theme_covers, "tcov");
        }
        // accent swatches (themes with their own colour set it themselves)
        let (card, _) = if lk().accent.is_some() { (Rect::NOTHING, g.ui.interact(Rect::NOTHING, Id::unique("m-noacc"), Sense::hover())) } else { g.row("Accent colour", "", "accent") };
        let accents = crate::theme::ACCENTS;
        let mut x = card.right() - 22.0;
        for (i, (_, c)) in accents.iter().enumerate().rev() {
            if lk().accent.is_some() {
                break;
            }
            let center = pos2(x, card.center().y);
            let resp = click(g.ui, Rect::from_center_size(center, vec2(30.0, 40.0)), ("m-acc", i));
            g.p.circle_filled(center, 10.0, *c);
            if app.settings.accent == i {
                g.p.circle_stroke(center, 13.5, Stroke::new(1.6, lk().text));
            }
            if resp.clicked() {
                app.settings.accent = i;
                changed = true;
            }
            x -= 30.0;
        }
        changed |= g.toggle("Colour covers", "Draw covers in their own colours", &mut app.settings.full_colour, "fullcol");
        let sel = SCALES.iter().position(|v| (v - app.settings.ui_scale).abs() < 0.01).unwrap_or(1);
        g.choice("Text and buttons", "scale", &["Smaller", "Default", "Larger", "Largest"], sel);
        g.end();
    }

    // ASCII styles as tappable previews
    {
        let w = ui.available_width();
        let (hr, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
        text(ui.painter(), pos2(hr.left() + M + 4.0, hr.bottom() - 8.0), Align2::LEFT_BOTTOM, "ASCII STYLE", f(11.0, Fam::MonoMed), lk().muted, 1.8, None);
        let names = art::style_names();
        let gap = 10.0;
        let per = 4usize;
        let tile = (w - 2.0 * M - gap * (per - 1) as f32) / per as f32;
        let rows_n = names.len().div_ceil(per);
        let (r, _) = ui.allocate_exact_size(vec2(w, rows_n as f32 * (tile + 30.0)), Sense::hover());
        let p = ui.painter().clone();
        let (cid, url) = app.now.as_ref().map(|t| (t.id.clone(), t.cover_url())).unwrap_or_default();
        let cover = (!cid.is_empty()).then(|| app.art.get(&cid, || url)).flatten();
        let pal = if cid.is_empty() { th::PALETTES[4] } else { th::palette_for(&cid) };
        for (k, name) in names.iter().enumerate() {
            let c = Rect::from_min_size(pos2(r.left() + M + (k % per) as f32 * (tile + gap), r.top() + (k / per) as f32 * (tile + 30.0)), vec2(tile, tile));
            let resp = click(ui, Rect::from_min_max(c.min, c.max + vec2(0.0, 22.0)), ("m-style", k));
            let bg = match &cover {
                Some(cv) if app.settings.full_colour => cv.tile_colour(),
                _ => pal.bg,
            };
            p.rect_filled(c, CornerRadius::same(10), bg);
            art::set_style(k);
            art::paint(&p, c.shrink(5.0), cover.as_deref(), if cid.is_empty() { 11 } else { art::hash(&cid) }, 16, pal.ink, &Fam::Mono.family());
            let active = app.settings.charset == k;
            if active {
                p.rect_stroke(c.expand(2.0), CornerRadius::same(12), Stroke::new(2.0, accent()), StrokeKind::Outside);
            }
            text(&p, pos2(c.center().x, c.bottom() + 6.0), Align2::CENTER_TOP, name, f(11.5, Fam::Medium), if active { accent() } else { lk().muted }, 0.0, Some(tile + gap));
            if resp.clicked() {
                app.settings.charset = k;
                changed = true;
            }
        }
        art::set_style(app.settings.charset);
    }

    {
        let mut g = Group::new(ui, "Library");
        if g.link("Import from Spotify", "Bring over liked songs and playlists", "import", false) {
            app.go(View::Import);
        }
        let dir = app.settings.download_dir().display().to_string();
        g.row("Downloads folder", &dir, "dldir");
        let conf = app.confirm;
        let confirming = |k: &str| conf.is_some_and(|(c, t)| c == k && t.elapsed() < Duration::from_secs(4));
        let ch = confirming("hist");
        if g.link(if ch { "Tap again to clear history" } else { "Clear history" }, "", "clrhist", true) {
            if ch {
                app.lib.history.clear();
                app.lib.save();
                app.confirm = None;
                app.set_status("history cleared");
            } else {
                app.confirm = Some(("hist", Instant::now()));
            }
        }
        let cl = confirming("liked");
        if g.link(if cl { "Tap again to clear liked songs" } else { "Clear liked songs" }, "", "clrliked", true) {
            if cl {
                app.lib.liked.clear();
                app.lib.save();
                app.confirm = None;
                app.set_status("liked songs cleared");
            } else {
                app.confirm = Some(("liked", Instant::now()));
            }
        }
        g.end();
    }

    {
        let mut g = Group::new(ui, "About");
        g.row(&format!("tunebox {}", env!("CARGO_PKG_VERSION")), "github.com/xdvae/music_thing", "about");
        let (checking, avail, err, checked) = {
            let u = crate::updater::lock(&app.update);
            (u.checking, u.available.as_ref().map(|r| r.version.clone()), u.error.clone(), u.checked)
        };
        let (label, sub) = match (&avail, checking, &err) {
            (_, true, _) => ("Checking…".to_string(), String::new()),
            (Some(v), _, _) => (format!("Update to {v}"), "Download and install the new version".to_string()),
            (None, _, Some(e)) => ("Check for updates".to_string(), format!("couldn't check: {e}")),
            (None, _, None) if checked => ("Check for updates".to_string(), "You're on the latest version".to_string()),
            _ => ("Check for updates".to_string(), String::new()),
        };
        if g.link(&label, &sub, "update", false) {
            if avail.is_some() {
                ui_hide_banner_off(g.ui);
                crate::updater::install(&app.update, g.ui.ctx().clone());
            } else {
                crate::updater::check(&app.update, g.ui.ctx().clone());
            }
        }
        changed |= g.toggle("Check on start", "Look for a new version when tunebox opens", &mut app.settings.check_updates, "autoupd");
        g.end();
    }
    playback_log(ui);

    if changed {
        if app.settings.keep_shuffle {
            app.lib.shuffle = app.shuffle;
            app.lib.save();
        }
        app.settings_changed();
    }
}

// ---------- import from Spotify ----------

/// A rounded text field; returns its response.
fn field(ui: &mut Ui, r: Rect, value: &mut String, hint: &str, id: &str) -> Response {
    ui.painter().rect_filled(r, CornerRadius::same(10), lk().bg);
    if click(ui, r, (id, "box")).clicked() {
        ui.ctx().memory_mut(|m| m.request_focus(Id::unique(id)));
    }
    // in a child ui, so the page's layout cursor isn't moved back up
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(vec2(14.0, 12.0))));
    child.add_sized(
        r.shrink2(vec2(14.0, 12.0)).size(),
        egui::TextEdit::singleline(value)
            .id(Id::unique(id))
            .frame(egui::Frame::NONE)
            .hint_text(egui::RichText::new(hint).color(lk().dim).font(f(14.5, Fam::Body)))
            .font(f(14.5, Fam::Body))
            .text_color(lk().text)
            .margin(egui::Margin::ZERO),
    )
}

fn import_m(app: &mut App, ui: &mut Ui) {
    use crate::spotify::{Phase, Source};
    back_row(app, ui, "Library");
    let w = ui.available_width();
    let inner = w - 2.0 * M;
    {
        let p = ui.painter().clone();
        let g = th::layout_wrap(&p, "Import from Spotify", f(28.0, Fam::Display), lk().text, -1.0, inner, 2, Some(30.0));
        let (r, _) = ui.allocate_exact_size(vec2(w, g.size().y + 8.0), Sense::hover());
        p.galley(pos2(r.left() + M, r.top()), g, lk().text);
        let g2 = th::layout_wrap(&p, "Songs are matched on YouTube Music and added to your Liked songs.", f(14.0, Fam::Body), lk().muted, 0.0, inner, 3, None);
        let (r2, _) = ui.allocate_exact_size(vec2(w, g2.size().y + 18.0), Sense::hover());
        p.galley(pos2(r2.left() + M, r2.top() + 4.0), g2, lk().muted);
    }

    let busy = app.import.as_ref().is_some_and(|j| matches!(j.lock().phase, Phase::Reading | Phase::SigningIn | Phase::Matching));

    // progress
    if let Some(job) = app.import.clone() {
        let st = job.lock();
        let done = job.done_count.load(std::sync::atomic::Ordering::Relaxed);
        let found = job.found_count.load(std::sync::atomic::Ordering::Relaxed);
        let (head, sub) = match &st.phase {
            Phase::Reading => ("Reading your songs…".to_string(), String::new()),
            Phase::SigningIn => ("Waiting for Spotify…".to_string(), "Allow access in the browser, then come back here.".to_string()),
            Phase::Matching => (format!("Matching “{}”", st.name), format!("{done} of {} checked · {found} found", st.total)),
            Phase::Done => (format!("Added {found} of {} songs", st.total), if st.missed.is_empty() { "All done.".to_string() } else { format!("{} couldn't be matched (below).", st.missed.len()) }),
            Phase::Failed(e) => ("Couldn't import".to_string(), e.clone()),
        };
        let frac = if st.total > 0 { done as f32 / st.total as f32 } else { 0.0 };
        let missed = st.missed.clone();
        let phase = st.phase.clone();
        drop(st);
        let p = ui.painter().clone();
        let g = th::layout_wrap(&p, &sub, f(13.0, Fam::Body), lk().muted, 0.0, inner - 32.0, 4, None);
        let h = 70.0 + g.size().y + 24.0;
        let (r, _) = ui.allocate_exact_size(vec2(w, h + 12.0), Sense::hover());
        let c = Rect::from_min_size(pos2(r.left() + M, r.top()), vec2(inner, h));
        p.rect_filled(c, CornerRadius::same(14), lk().card);
        text(&p, c.min + vec2(16.0, 16.0), Align2::LEFT_TOP, &head, f(16.0, Fam::Medium), if matches!(phase, Phase::Failed(_)) { th::RED } else { lk().text }, 0.0, Some(inner - 110.0));
        p.galley(c.min + vec2(16.0, 42.0), g, lk().muted);
        let bar = Rect::from_min_size(pos2(c.left() + 16.0, c.bottom() - 18.0), vec2(inner - 32.0, 4.0));
        p.rect_filled(bar, CornerRadius::same(2), lk().faint);
        p.rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * frac, 4.0)), CornerRadius::same(2), accent());
        let br = Rect::from_min_size(pos2(c.right() - 86.0, c.top() + 10.0), vec2(74.0, 34.0));
        if busy {
            if pill(ui, &p, br, "Stop", false, "m-imp-stop") {
                job.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        } else if pill(ui, &p, br, "Close", false, "m-imp-close") {
            app.import = None;
        }
        if !busy && !missed.is_empty() {
            section(ui, "Not found", "tap one to search for it", None);
            for (i, m) in missed.iter().take(60).enumerate() {
                let s = if m.artist.is_empty() { m.title.clone() } else { format!("{} — {}", m.title, m.artist) };
                let (rr, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
                let resp = click(ui, rr, ("m-missed", i));
                text(&p, pos2(rr.left() + M, rr.center().y), Align2::LEFT_CENTER, &s, f(14.0, Fam::Body), lk().muted, 0.0, Some(inner));
                if resp.clicked() {
                    let q = format!("{} {}", m.title, m.artist).trim().to_string();
                    app.query = q.clone();
                    app.start_search(&q);
                }
            }
        }
    }

    // a card with a number, a title and some help
    let card = |ui: &mut Ui, n: &str, head: &str, help: &str, body_h: f32| -> Rect {
        let p = ui.painter().clone();
        let g = th::layout_wrap(&p, help, f(13.0, Fam::Body), lk().muted, 0.0, inner - 32.0, 8, None);
        let h = 54.0 + g.size().y + 14.0 + body_h + 16.0;
        let (r, _) = ui.allocate_exact_size(vec2(w, h + 12.0), Sense::hover());
        let c = Rect::from_min_size(pos2(r.left() + M, r.top()), vec2(inner, h));
        p.rect_filled(c, CornerRadius::same(14), lk().card);
        text(&p, c.min + vec2(16.0, 18.0), Align2::LEFT_TOP, n, f(12.0, Fam::MonoMed), accent(), 0.0, None);
        text(&p, c.min + vec2(42.0, 16.0), Align2::LEFT_TOP, head, f(16.0, Fam::Medium), lk().text, 0.0, Some(inner - 58.0));
        p.galley(c.min + vec2(16.0, 50.0), g.clone(), lk().muted);
        Rect::from_min_size(pos2(c.left() + 16.0, c.top() + 54.0 + g.size().y + 14.0), vec2(inner - 32.0, body_h))
    };

    // 1. a link
    let body = card(ui, "01", "Playlist or album link", "Paste a public Spotify link (first 100 songs). For liked songs: in Spotify, select them all and add them to a new playlist, then share its link.", 100.0);
    let fr = Rect::from_min_size(body.min, vec2(body.width(), 46.0));
    let resp = field(ui, fr, &mut app.import_link, "open.spotify.com/playlist/…", "m-imp-link");
    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let p = ui.painter().clone();
    if (pill(ui, &p, Rect::from_min_size(pos2(body.left(), body.top() + 54.0), vec2(body.width(), 46.0)), "Import playlist", true, "m-imp-link-go") || enter)
        && !busy
        && !app.import_link.trim().is_empty()
    {
        let l = app.import_link.trim().to_string();
        app.start_import(Source::Link(l));
    }

    // 2. a file
    let on_phone = cfg!(target_os = "android");
    let body = card(
        ui,
        "02",
        "Spotify data file",
        "In Spotify: Account → Privacy → Download your data. Use YourLibrary.json (all liked songs) or Playlist1.json. Exportify CSVs and “Artist - Title” lists work too.",
        if on_phone { 46.0 } else { 100.0 },
    );
    if on_phone {
        if pill(ui, &p, Rect::from_min_size(body.min, vec2(body.width(), 46.0)), "Choose file", true, "m-imp-pick") && !busy {
            #[cfg(target_os = "android")]
            crate::android::pick_file();
        }
    } else {
        let fr = Rect::from_min_size(body.min, vec2(body.width(), 46.0));
        let resp = field(ui, fr, &mut app.import_path, "path to the file", "m-imp-path");
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if (pill(ui, &p, Rect::from_min_size(pos2(body.left(), body.top() + 54.0), vec2(body.width(), 46.0)), "Import file", true, "m-imp-file-go") || enter)
            && !busy
            && !app.import_path.trim().is_empty()
        {
            let path = std::path::PathBuf::from(app.import_path.trim().trim_matches('"'));
            app.start_import(Source::File(path));
        }
    }

    // 3. sign in with your own Spotify app
    let help = format!(
        "Gets every liked song. Create a free app at developer.spotify.com/dashboard, add the redirect URI {} and paste its Client ID here.",
        crate::spotify::REDIRECT_URI
    );
    let body = card(ui, "03", "Sign in with your Spotify app", &help, 154.0);
    let fr = Rect::from_min_size(body.min, vec2(body.width(), 46.0));
    field(ui, fr, &mut app.settings.spotify_client_id, "Client ID", "m-imp-cid");
    if pill(ui, &p, Rect::from_min_size(pos2(body.left(), body.top() + 54.0), vec2(body.width(), 46.0)), "Connect", true, "m-imp-connect") && !busy {
        app.settings.save();
        let client_id = app.settings.spotify_client_id.trim().to_string();
        app.start_import(Source::Account { client_id });
    }
    if pill(ui, &p, Rect::from_min_size(pos2(body.left(), body.top() + 108.0), vec2(body.width(), 46.0)), "Open Spotify dashboard", false, "m-imp-dash") {
        crate::settings::open_url("https://developer.spotify.com/dashboard");
    }
}
