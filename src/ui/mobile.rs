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

pub fn draw(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    PAD_V.with(|p| p.set(M));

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
    ui.painter().rect_filled(full, CornerRadius::ZERO, th::BG);
    let kb_open = kb > 60.0;
    let show_mini = app.now.is_some() && !kb_open;
    let tab_h = if kb_open { 0.0 } else { TAB_H + bottom };
    let content_bottom = full.bottom() - if kb_open { kb } else { tab_h + if show_mini { MINI_H + 12.0 } else { 0.0 } };
    let content = Rect::from_min_max(pos2(full.left(), full.top() + top), pos2(full.right(), content_bottom.max(full.top() + top + 80.0)));

    page(app, ui, content);
    if show_mini {
        let r = Rect::from_min_size(pos2(full.left() + 8.0, content.bottom() + 4.0), vec2(full.width() - 16.0, MINI_H));
        mini_player(app, ui, r);
    }
    if !kb_open {
        tab_bar(app, ui, Rect::from_min_max(pos2(full.left(), full.bottom() - tab_h), full.max), bottom);
    }
    // toasts sit above the mini player, or at the bottom of the player
    let toast_at = if app.now_view { Rect::from_min_max(full.min, pos2(full.right(), full.bottom() - bottom - 8.0)) } else { content };
    toast(app, ui, toast_at);

    // the full-screen player slides up over everything
    let shown = app.now_view && app.now.is_some();
    let t = ease(ctx.animate_bool_with_time(Id::unique("m-np-anim"), shown, 0.28));
    if t > 0.001 {
        let r = full.translate(vec2(0.0, (1.0 - t) * full.height()));
        // drawn last in the same layer, so it sits on top and takes the taps
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::top_down(egui::Align::Min)));
        child.set_clip_rect(full);
        now_playing_m(app, &mut child, r, top, bottom);
    }
    if let Some(s) = sheet {
        action_sheet(app, ui, full, bottom, s);
    }
    picker_sheet(app, ui, full, bottom);
}

// ---------- tab bar, mini player, toast ----------

fn tab_bar(app: &mut App, ui: &mut Ui, r: Rect, bottom: f32) {
    let p = ui.painter().clone();
    p.rect_filled(r, CornerRadius::ZERO, th::BAR);
    p.line_segment([r.left_top(), r.right_top()], Stroke::new(1.0, th::LINE));
    let current = tab_of(&app.view);
    let tabs = [(Tab::Home, Nav::Home, "Home"), (Tab::Search, Nav::Search, "Search"), (Tab::Library, Nav::Liked, "Library"), (Tab::Settings, Nav::Settings, "Settings")];
    let w = r.width() / tabs.len() as f32;
    for (i, (tab, icon, name)) in tabs.into_iter().enumerate() {
        let cell = Rect::from_min_size(pos2(r.left() + i as f32 * w, r.top()), vec2(w, r.height() - bottom));
        let resp = click(ui, cell, ("m-tab", i));
        let active = current == tab;
        let col = if active { th::TEXT } else { th::MUTED };
        nav_icon(&p, pos2(cell.center().x, cell.top() + 22.0), icon, col);
        text(&p, pos2(cell.center().x, cell.top() + 40.0), Align2::CENTER_TOP, name, f(11.0, if active { Fam::Medium } else { Fam::Body }), col, 0.0, None);
        if active {
            p.rect_filled(Rect::from_center_size(pos2(cell.center().x, cell.top() + 2.0), vec2(22.0, 3.0)), CornerRadius::same(2), th::accent());
        }
        if resp.clicked() {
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

fn mini_player(app: &mut App, ui: &mut Ui, r: Rect) {
    let Some(t) = app.now.clone() else { return };
    let p = ui.painter().clone();
    let pal = th::palette_for(&t.id);
    let bg = pal.bg.lerp_to_gamma(th::CARD, 0.55);
    p.rect_filled(r, CornerRadius::same(14), bg);

    let resp = ui.interact(r, ui.scope_id().with("m-mini"), Sense::click_and_drag());
    // swipe up opens the player
    if resp.drag_stopped() && resp.drag_delta().y < -20.0 || resp.dragged() && ui.input(|i| i.pointer.delta().y) < -6.0 {
        app.now_view = true;
    }

    let cov = Rect::from_min_size(r.min + vec2(10.0, 10.0), vec2(r.height() - 20.0, r.height() - 20.0));
    rcover(app, &p, cov, &t.id, || t.cover_url(), 8);
    let play_c = pos2(r.right() - 30.0, r.center().y);
    let like_c = pos2(r.right() - 76.0, r.center().y);
    let tx = cov.right() + 12.0;
    let tw = like_c.x - 26.0 - tx;
    text(&p, pos2(tx, r.center().y - 1.0), Align2::LEFT_BOTTOM, &t.title, f(14.5, Fam::Medium), th::TEXT, 0.0, Some(tw));
    let sub = if app.state == State::Loading || app.resuming.is_some() { "loading…".to_string() } else { t.artist.clone() };
    text(&p, pos2(tx, r.center().y + 2.0), Align2::LEFT_TOP, &sub, f(12.5, Fam::Body), th::MUTED, 0.0, Some(tw));

    let liked = app.lib.is_liked(&t.id);
    let lresp = click(ui, Rect::from_center_size(like_c, vec2(44.0, 44.0)), "m-mini-like");
    heart(&p, like_c, liked, if liked { song_accent(app) } else { th::TEXT });
    if lresp.clicked() {
        app.toggle_like(&t);
    }
    let presp = click(ui, Rect::from_center_size(play_c, vec2(48.0, 48.0)), "m-mini-play");
    play_glyph(app, &p, play_c, 20.0, th::TEXT);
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
    let g = th::layout_wrap(&p, &app.status, f(13.0, Fam::Body), th::TEXT, 0.0, w - 28.0, 3, None);
    let h = g.size().y + 22.0;
    let r = Rect::from_min_size(pos2(content.left() + M, content.bottom() - h - 10.0), vec2(w, h));
    let fade = (1.0 - (app.status_at.elapsed().as_secs_f32() - 4.4).max(0.0) / 0.6).clamp(0.0, 1.0);
    p.rect_filled(r, CornerRadius::same(12), th::CARD_HI.gamma_multiply(fade));
    p.galley(r.min + vec2(14.0, 11.0), g, th::TEXT.gamma_multiply(fade));
    ui.ctx().request_repaint_after(Duration::from_millis(200));
}

// ---------- small pieces ----------

/// An ASCII cover with rounded corners.
fn rcover(app: &App, painter: &egui::Painter, rect: Rect, id: &str, url: impl FnOnce() -> String, radius: u8) {
    let pal = th::palette_for(id);
    let c = app.art.get(id, url);
    let bg = match &c {
        Some(c) if art::full_colour() => c.tile_colour(),
        _ => pal.bg,
    };
    painter.rect_filled(rect, CornerRadius::same(radius), bg);
    let cols = if rect.width() < 100.0 { (rect.width() / 4.0) as usize } else { (rect.width() / 6.4) as usize }.clamp(9, 48);
    art::paint(painter, rect.shrink(rect.width() * 0.08), c.as_deref(), art::hash(id), cols, pal.ink, &Fam::Mono.family());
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
        p.rect_filled(r, CornerRadius::same((r.height() / 2.0) as u8), th::accent().gamma_multiply(if down { 0.8 } else { 1.0 }));
        text(p, r.center(), Align2::CENTER_CENTER, label, f(15.0, Fam::Medium), Color32::WHITE, 0.0, None);
    } else {
        p.rect_filled(r, CornerRadius::same((r.height() / 2.0) as u8), Color32::from_white_alpha(if down { 30 } else { 16 }));
        text(p, r.center(), Align2::CENTER_CENTER, label, f(15.0, Fam::Medium), th::TEXT, 0.0, None);
    }
    resp.clicked()
}

/// A row of segments ("Songs | Albums"); returns the tapped one.
fn segmented(ui: &Ui, p: &egui::Painter, r: Rect, options: &[&str], selected: usize, id: &str) -> Option<usize> {
    p.rect_filled(r, CornerRadius::same(10), th::CARD);
    let w = r.width() / options.len() as f32;
    let mut out = None;
    for (i, o) in options.iter().enumerate() {
        let cell = Rect::from_min_size(pos2(r.left() + i as f32 * w, r.top()), vec2(w, r.height())).shrink(3.0);
        let resp = click(ui, cell, (id, i));
        if i == selected {
            p.rect_filled(cell, CornerRadius::same(8), th::CARD_HI);
        }
        text(p, cell.center(), Align2::CENTER_CENTER, o, f(14.0, if i == selected { Fam::Medium } else { Fam::Body }), if i == selected { th::TEXT } else { th::MUTED }, 0.0, Some(cell.width() - 8.0));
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
    text(ui.painter(), pos2(r.left() + M, r.bottom() - 8.0), Align2::LEFT_BOTTOM, s, f(30.0, Fam::Display), th::TEXT, -1.0, Some(w - 2.0 * M - 90.0));
    r
}

/// A row with a back arrow (and an optional title).
fn back_row(app: &mut App, ui: &mut Ui, label_s: &str) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 50.0), Sense::hover());
    let p = ui.painter().clone();
    let b = Rect::from_min_size(pos2(r.left() + 6.0, r.top() + 3.0), vec2(44.0, 44.0));
    let resp = click(ui, b, "m-back");
    chevron(&p, b.center(), 16.0, "left", th::TEXT);
    if !label_s.is_empty() {
        text(&p, pos2(b.right() + 4.0, b.center().y), Align2::LEFT_CENTER, label_s, f(15.0, Fam::Medium), th::TEXT, 0.0, Some(w - 80.0));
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
    text(&p, pos2(r.left() + M, r.top() + 14.0), Align2::LEFT_TOP, s, f(20.0, Fam::Display), th::TEXT, -0.5, Some(w - 2.0 * M - 70.0));
    if !sub.is_empty() {
        text(&p, pos2(r.left() + M, r.top() + 40.0), Align2::LEFT_TOP, sub, f(12.5, Fam::Body), th::MUTED, 0.0, Some(w - 2.0 * M));
    }
    let mut clicked = false;
    if let Some(a) = action {
        let ar = Rect::from_min_size(pos2(r.right() - M - 70.0, r.top() + 8.0), vec2(70.0, 32.0));
        let resp = click(ui, ar, ("m-sec-act", s));
        text(&p, pos2(ar.right(), ar.center().y), Align2::RIGHT_CENTER, a, f(13.0, Fam::Medium), th::MUTED, 0.0, None);
        clicked = resp.clicked();
    }
    clicked
}

fn empty_state(ui: &mut Ui, head: &str, body: &str) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 150.0), Sense::hover());
    let p = ui.painter().clone();
    text(&p, pos2(r.center().x, r.top() + 34.0), Align2::CENTER_CENTER, "♪", f(28.0, Fam::Body), th::DIM, 0.0, None);
    text(&p, pos2(r.center().x, r.top() + 68.0), Align2::CENTER_TOP, head, f(16.0, Fam::Medium), th::TEXT, 0.0, Some(w - 2.0 * M));
    let g = th::layout_wrap(&p, body, f(13.0, Fam::Body), th::MUTED, 0.0, w - 4.0 * M, 3, None);
    let gw = g.size().x;
    p.galley(pos2(r.center().x - gw / 2.0, r.top() + 94.0), g, th::MUTED);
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
            p.rect_filled(r, CornerRadius::ZERO, th::CARD);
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
        text(&p, pos2(title_x, r.center().y - 1.0), Align2::LEFT_BOTTOM, &t.title, f(15.5, Fam::Medium), if is_now { song_accent(app) } else { th::TEXT }, 0.0, Some(tw - (title_x - tx)));
        let mut sub = t.artist.clone();
        if let Some(d) = t.duration_secs {
            sub = if sub.is_empty() { fmt_clock(d) } else { format!("{sub} · {}", fmt_clock(d)) };
        }
        let mut sx = tx;
        if app.lib.local_file(&t.id).is_some() {
            let dr = text(&p, pos2(tx, r.center().y + 3.0), Align2::LEFT_TOP, "↓", f(12.5, Fam::MonoMed), th::accent(), 0.0, None);
            sx = dr.right() + 5.0;
        }
        text(&p, pos2(sx, r.center().y + 3.0), Align2::LEFT_TOP, &sub, f(13.0, Fam::Body), th::MUTED, 0.0, Some(tw - (sx - tx)));
        dots(&p, more.center(), th::MUTED);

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

fn page(app: &mut App, ui: &mut Ui, rect: Rect) {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
    child.set_clip_rect(rect);
    let ui = &mut child;
    if let View::Search(s) = app.view.clone() {
        search_page_m(app, ui, s);
        return;
    }
    let salt = match &app.view {
        View::Album(a) => format!("m-album-{}", a.album.browse_id),
        View::List(t, _) => format!("m-list-{t}"),
        v => format!("m-{:?}", nav_of(v)),
    };
    egui::ScrollArea::vertical().id_salt(salt).auto_shrink(false).show(ui, |ui| {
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

fn home_m(app: &mut App, ui: &mut Ui) {
    let w = ui.available_width();
    let inner = w - 2.0 * M;
    {
        let (r, _) = ui.allocate_exact_size(vec2(w, 84.0), Sense::hover());
        let p = ui.painter().clone();
        text(&p, pos2(r.left() + M, r.top() + 18.0), Align2::LEFT_TOP, "TUNEBOX", f(11.0, Fam::MonoMed), th::accent(), 2.4, None);
        text(&p, pos2(r.left() + M, r.top() + 36.0), Align2::LEFT_TOP, greeting(), f(30.0, Fam::Display), th::TEXT, -1.0, Some(inner));
    }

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
            p.rect_filled(c, CornerRadius::same(8), if resp.is_pointer_button_down_on() { th::CARD_HI } else { th::CARD });
            rcover(app, &p, Rect::from_min_size(c.min, vec2(ch, ch)), &t.id, || t.cover_url(), 8);
            let g = th::layout_wrap(&p, &t.title, f(13.0, Fam::Medium), th::TEXT, 0.0, cw - ch - 20.0, 2, None);
            let gy = c.center().y - g.size().y / 2.0;
            p.galley(pos2(c.left() + ch + 10.0, gy), g, th::TEXT);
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
                let pal = th::palette_for(&t.id);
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

    // recommendation sections as tile grids
    let sections = app.recs.clone();
    if sections.is_empty() {
        ui.add_space(20.0);
        empty_state(ui, if app.recs_loading { "Finding songs for you…" } else { "Nothing here yet" }, "Play a few songs and recommendations show up here.");
    }
    let cols = if inner >= 560.0 { 3 } else { 2 };
    let gap = 14.0;
    let tile = (inner - gap * (cols - 1) as f32) / cols as f32;
    for (si, sec) in sections.iter().enumerate() {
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
            text(&p, pos2(c.left(), c.bottom() + 8.0), Align2::LEFT_TOP, &t.title, f(14.0, Fam::Medium), th::TEXT, 0.0, Some(tile));
            text(&p, pos2(c.left(), c.bottom() + 27.0), Align2::LEFT_TOP, &t.artist, f(12.5, Fam::Body), th::MUTED, 0.0, Some(tile));
            if resp.clicked() {
                app.play_at(sec.tracks.clone(), i);
            }
            if resp.long_touched() || resp.secondary_clicked() {
                open_sheet(ui, Sheet { track: t.clone(), idx: i, kind: 0 });
            }
        }
    }
}

fn search_page_m(app: &mut App, ui: &mut Ui, s: SearchView) {
    let w = ui.available_width();
    title(ui, "Search");
    // the search field
    let (fr, _) = ui.allocate_exact_size(vec2(w, 60.0), Sense::hover());
    let field = Rect::from_min_size(pos2(fr.left() + M, fr.top() + 4.0), vec2(w - 2.0 * M, 48.0));
    let p = ui.painter().clone();
    p.rect_filled(field, CornerRadius::same(12), th::CARD);
    magnifier(&p, pos2(field.left() + 22.0, field.center().y), th::MUTED);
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
            .hint_text(egui::RichText::new("Songs, artists, albums").color(th::DIM).font(f(15.5, Fam::Body)))
            .font(f(15.5, Fam::Body))
            .text_color(th::TEXT)
            .margin(egui::Margin::ZERO),
    );
    if has_text {
        let x = Rect::from_center_size(pos2(field.right() - 22.0, field.center().y), vec2(40.0, 40.0));
        let xr = click(ui, x, "m-search-clear");
        p.circle_filled(x.center(), 10.0, th::DIM);
        text(&p, x.center(), Align2::CENTER_CENTER, "×", f(15.0, Fam::Medium), th::BG, 0.0, None);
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
    egui::ScrollArea::vertical().id_salt(salt).auto_shrink(false).show(ui, |ui| {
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
            p.rect_filled(r, CornerRadius::ZERO, th::CARD);
        }
        magnifier(&p, pos2(r.left() + M + 8.0, r.center().y), th::MUTED);
        text(&p, pos2(r.left() + M + 34.0, r.center().y), Align2::LEFT_CENTER, t, f(15.5, if i == 0 { Fam::Medium } else { Fam::Body }), th::TEXT, 0.0, Some(w - 2.0 * M - 70.0));
        // fill the box with this text without searching yet
        let fill = Rect::from_center_size(pos2(r.right() - M - 10.0, r.center().y), vec2(44.0, 44.0));
        let fresp = click(ui, fill, ("m-sg-fill", i));
        p.line_segment([fill.center() + vec2(5.0, 5.0), fill.center() + vec2(-5.0, -5.0)], Stroke::new(1.8, th::MUTED));
        p.line_segment([fill.center() + vec2(-5.0, -5.0), fill.center() + vec2(1.0, -5.0)], Stroke::new(1.8, th::MUTED));
        p.line_segment([fill.center() + vec2(-5.0, -5.0), fill.center() + vec2(-5.0, 1.0)], Stroke::new(1.8, th::MUTED));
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
            p.rect_filled(r, CornerRadius::ZERO, th::CARD);
        }
        let cov = Rect::from_min_size(pos2(r.left() + M, r.top() + 8.0), vec2(60.0, 60.0));
        rcover(app, &p, cov, &a.browse_id, || a.cover_url(), 8);
        let tx = cov.right() + 14.0;
        let tw = r.right() - M - 24.0 - tx;
        text(&p, pos2(tx, r.center().y - 1.0), Align2::LEFT_BOTTOM, &a.title, f(15.5, Fam::Medium), th::TEXT, 0.0, Some(tw));
        let sub = [a.kind.as_str(), a.artist.as_str(), a.year.as_str()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" · ");
        text(&p, pos2(tx, r.center().y + 3.0), Align2::LEFT_TOP, &sub, f(13.0, Fam::Body), th::MUTED, 0.0, Some(tw));
        chevron(&p, pos2(r.right() - M - 6.0, r.center().y), 12.0, "right", th::DIM);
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
    let g = th::layout_wrap(&p, title_s, f(24.0, Fam::Display), th::TEXT, -0.8, w - 2.0 * M, 2, Some(26.0));
    let (tr, _) = ui.allocate_exact_size(vec2(w, g.size().y + 14.0), Sense::hover());
    p.galley(pos2(tr.center().x - g.size().x / 2.0, tr.top() + 10.0), g, th::TEXT);
    let (ar, _) = ui.allocate_exact_size(vec2(w, 44.0), Sense::hover());
    let at = text(&p, pos2(ar.center().x, ar.top() + 4.0), Align2::CENTER_TOP, &a.album.artist, f(15.0, Fam::Medium), th::accent(), 0.0, Some(w - 2.0 * M));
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
    text(&p, pos2(ar.center().x, ar.top() + 26.0), Align2::CENTER_TOP, &meta, f(12.5, Fam::Body), th::MUTED, 0.0, Some(w - 2.0 * M));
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
    p.rect_filled(ib, CornerRadius::same(18), th::CARD);
    text(&p, ib.center(), Align2::CENTER_CENTER, "+ Import", f(13.5, Fam::Medium), th::TEXT, 0.0, None);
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
        let g = th::layout_wrap(&p, l, f(11.5, Fam::Mono), th::MUTED, 0.0, w - 2.0 * M, 6, None);
        let (r, _) = ui.allocate_exact_size(vec2(w, g.size().y + 8.0), Sense::hover());
        p.galley(pos2(r.left() + M, r.top() + 4.0), g, th::MUTED);
    }
}

// ---------- the full-screen player ----------

fn now_playing_m(app: &mut App, ui: &mut Ui, r: Rect, top: f32, bottom: f32) {
    let Some(t) = app.now.clone() else { return };
    let (full, _) = ui.allocate_exact_size(r.size(), Sense::click());
    let p = ui.painter().clone();
    let pal = th::palette_for(&t.id);
    let c = app.art.get(&t.id, || t.cover_url());
    let tint = match &c {
        Some(c) if art::full_colour() => c.tile_colour(),
        _ => pal.bg,
    };
    // background: the song's colour fading into the page colour
    p.rect_filled(full, CornerRadius::ZERO, th::BG);
    let mut mesh = egui::Mesh::default();
    let mid = full.top() + full.height() * 0.62;
    let top_c = tint.lerp_to_gamma(th::BG, 0.25);
    mesh.colored_vertex(full.left_top(), top_c);
    mesh.colored_vertex(full.right_top(), top_c);
    mesh.colored_vertex(pos2(full.right(), mid), th::BG);
    mesh.colored_vertex(pos2(full.left(), mid), th::BG);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(Shape::mesh(mesh));

    // swipe down anywhere to close (made first, so the buttons sit on top of it)
    let sresp = ui.interact(full, ui.scope_id().with("m-np-swipe"), Sense::drag());
    if sresp.drag_stopped() && sresp.drag_delta().y > 0.0 && ui.input(|i| i.pointer.velocity().y) > 300.0 {
        app.now_view = false;
    }

    let w = full.width();
    let x0 = full.left() + 24.0;
    let inner = w - 48.0;

    // top row: close, label, more
    let ty = full.top() + top + 30.0;
    let close = Rect::from_center_size(pos2(full.left() + 30.0, ty), vec2(48.0, 48.0));
    let cresp = click(ui, close, "m-np-close");
    chevron(&p, close.center(), 18.0, "down", th::TEXT);
    if cresp.clicked() {
        app.now_view = false;
    }
    text(&p, pos2(full.center().x, ty - 8.0), Align2::CENTER_CENTER, "PLAYING FROM", f(10.0, Fam::MonoMed), th::MUTED, 1.6, None);
    let from = t.album.clone().filter(|a| !a.is_empty()).unwrap_or_else(|| "your queue".into());
    text(&p, pos2(full.center().x, ty + 9.0), Align2::CENTER_CENTER, &from, f(13.0, Fam::Medium), th::TEXT, 0.0, Some(w - 140.0));
    let more = Rect::from_center_size(pos2(full.right() - 30.0, ty), vec2(48.0, 48.0));
    let mresp = click(ui, more, "m-np-more");
    dots(&p, more.center(), th::TEXT);
    if mresp.clicked() {
        open_sheet(ui, Sheet { track: t.clone(), idx: app.queue_pos, kind: 0 });
    }


    // everything below fits the height that's left
    let avail_h = full.height() - top - bottom;
    let below = 300.0; // title, seek bar, controls, the row of tabs
    let side = inner.min(avail_h - 90.0 - below).max(140.0);
    // on tall screens, spread the spare room above and below the cover
    let spare = (full.bottom() - bottom - 24.0 - (ty + 40.0) - (side + 290.0)).max(0.0);
    let cov = Rect::from_center_size(pos2(full.center().x, ty + 40.0 + spare * 0.4 + side / 2.0), vec2(side, side));
    p.rect_filled(cov.translate(vec2(0.0, 8.0)).expand(2.0), CornerRadius::same(16), Color32::from_black_alpha(70));
    rcover(app, &p, cov, &t.id, || t.cover_url(), 14);

    // title + like
    let mut y = cov.bottom() + 26.0 + spare * 0.15;
    let like_c = pos2(x0 + inner - 18.0, y + 14.0);
    let tg = th::layout_wrap(&p, &t.title, f(24.0, Fam::Display), th::TEXT, -0.6, inner - 50.0, 2, Some(26.0));
    let th_ = tg.size().y;
    p.galley(pos2(x0, y), tg, th::TEXT);
    y += th_ + 4.0;
    let ar = text(&p, pos2(x0, y), Align2::LEFT_TOP, &t.artist, f(16.0, Fam::Body), th::MUTED, 0.0, Some(inner - 50.0));
    if click(ui, ar.expand(4.0), "m-np-artist").clicked() && !t.artist.is_empty() {
        let q = t.artist.clone();
        app.now_view = false;
        app.query = q.clone();
        app.start_search(&q);
    }
    let liked = app.lib.is_liked(&t.id);
    let lresp = click(ui, Rect::from_center_size(like_c, vec2(48.0, 48.0)), "m-np-like");
    text(&p, like_c, Align2::CENTER_CENTER, if liked { "♥" } else { "♡" }, f(26.0, Fam::Body), if liked { song_accent(app) } else { th::TEXT }, 0.0, None);
    if lresp.clicked() {
        app.toggle_like(&t);
    }
    y = ar.bottom() + 22.0;

    // seek bar
    seek_bar(app, ui, &p, Rect::from_min_size(pos2(x0, y), vec2(inner, 4.0)));
    y += 16.0;
    let pos = app.seek_drag.map(|s| s as u64).unwrap_or(app.position().as_secs());
    text(&p, pos2(x0, y), Align2::LEFT_TOP, &fmt_clock(pos), f(11.5, Fam::Mono), th::MUTED, 0.0, None);
    let dur = app.duration.map(|d| fmt_clock(d.as_secs())).unwrap_or_else(|| "-:--".into());
    text(&p, pos2(x0 + inner, y), Align2::RIGHT_TOP, &dur, f(11.5, Fam::Mono), th::MUTED, 0.0, None);
    y += 56.0;

    // controls
    let play_d = 70.0;
    let gap = ((inner - play_d) / 4.0 - play_d * 1.05).max(2.0);
    controls(app, ui, &p, full.center().x, y, play_d, th::TEXT, Color32::BLACK, gap, "m-np");
    y += play_d / 2.0 + 26.0;

    // lyrics / up next / related open a panel over the player
    let chips = [(NpTab::Lyrics, "Lyrics"), (NpTab::Queue, "Up next"), (NpTab::Similar, "Related")];
    let cw = (inner - 16.0) / 3.0;
    for (i, (tab, name)) in chips.into_iter().enumerate() {
        let cr = Rect::from_min_size(pos2(x0 + i as f32 * (cw + 8.0), y), vec2(cw, 40.0));
        let resp = click(ui, cr, ("m-np-chip", i));
        p.rect_filled(cr, CornerRadius::same(20), if resp.is_pointer_button_down_on() { th::CARD_HI } else { Color32::from_white_alpha(14) });
        text(&p, cr.center(), Align2::CENTER_CENTER, name, f(13.5, Fam::Medium), th::TEXT, 0.0, None);
        if resp.clicked() {
            app.np_tab = tab;
            match tab {
                NpTab::Lyrics => {
                    app.lyrics_scrolled = None;
                    app.ensure_lyrics();
                }
                NpTab::Similar => app.load_similar(&t),
                NpTab::Queue => {}
            }
            ui.ctx().data_mut(|d| d.insert_temp(panel_id(), true));
        }
    }

    // the panel
    let open: bool = ui.ctx().data(|d| d.get_temp(panel_id()).unwrap_or(false));
    let k = ease(ui.ctx().animate_bool_with_time(Id::unique("m-np-panel-anim"), open, 0.25));
    if k > 0.001 {
        let pr = Rect::from_min_max(pos2(full.left(), full.top() + top + 64.0), full.max).translate(vec2(0.0, (1.0 - k) * full.height()));
        np_panel(app, ui, pr, bottom, &t);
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
    p.rect_filled(Rect::from_min_size(r.min, vec2(r.width() * frac, r.height())), CornerRadius::same(2), th::TEXT);
    let knob = if app.seek_drag.is_some() { 9.0 } else { 6.5 };
    p.circle_filled(pos2(r.left() + r.width() * frac, r.center().y), knob, th::TEXT);
}

fn np_panel(app: &mut App, ui: &mut Ui, r: Rect, bottom: f32, t: &Track) {
    let p = ui.painter().clone();
    p.rect_filled(r, CornerRadius { nw: 20, ne: 20, sw: 0, se: 0 }, th::CARD);
    // grab handle + close
    p.rect_filled(Rect::from_center_size(pos2(r.center().x, r.top() + 10.0), vec2(40.0, 4.0)), CornerRadius::same(2), th::DIM);
    let head = Rect::from_min_size(r.min, vec2(r.width(), 64.0));
    let hresp = ui.interact(head, ui.scope_id().with("m-panel-head"), Sense::click_and_drag());
    if hresp.clicked() || (hresp.drag_stopped() && hresp.drag_delta().y > 30.0) {
        ui.ctx().data_mut(|d| d.insert_temp(panel_id(), false));
    }
    let tabs = [(NpTab::Lyrics, "Lyrics"), (NpTab::Queue, "Up next"), (NpTab::Similar, "Related")];
    let sel = tabs.iter().position(|(k, _)| *k == app.np_tab).unwrap_or(0);
    let seg = Rect::from_min_size(pos2(r.left() + M, r.top() + 22.0), vec2(r.width() - 2.0 * M, 38.0));
    if let Some(i) = segmented(ui, &p, seg, &["Lyrics", "Up next", "Related"], sel, "m-panel-seg") {
        app.np_tab = tabs[i].0;
        match app.np_tab {
            NpTab::Lyrics => {
                app.lyrics_scrolled = None;
                app.ensure_lyrics();
            }
            NpTab::Similar => app.load_similar(t),
            NpTab::Queue => {}
        }
    }
    let body = Rect::from_min_max(pos2(r.left(), seg.bottom() + 12.0), pos2(r.right(), r.bottom() - bottom));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body).layout(egui::Layout::top_down(egui::Align::Min)));
    child.set_clip_rect(body.intersect(ui.clip_rect()));
    let ui = &mut child;
    match app.np_tab {
        NpTab::Lyrics => {
            let lr = Rect::from_min_max(pos2(body.left() + M, body.top() + 34.0), pos2(body.right() - M, body.bottom() - 8.0));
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
                    text(&pp, pos2(tx, row.center().y - 1.0), Align2::LEFT_BOTTOM, &tr.title, f(15.0, Fam::Medium), th::TEXT, 0.0, Some(tw));
                    text(&pp, pos2(tx, row.center().y + 3.0), Align2::LEFT_TOP, &tr.artist, f(13.0, Fam::Body), th::MUTED, 0.0, Some(tw));
                    dots(&pp, more.center(), th::MUTED);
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
        p.rect_filled(r, CornerRadius { nw: 20, ne: 20, sw: 0, se: 0 }, th::CARD);
        p.rect_filled(Rect::from_center_size(pos2(r.center().x, r.top() + 10.0), vec2(40.0, 4.0)), CornerRadius::same(2), th::DIM);
        // which song
        let cov = Rect::from_min_size(pos2(r.left() + M, r.top() + 24.0), vec2(52.0, 52.0));
        rcover(app, &p, cov, &t.id, || t.cover_url(), 8);
        text(&p, pos2(cov.right() + 14.0, cov.center().y - 1.0), Align2::LEFT_BOTTOM, &t.title, f(16.0, Fam::Medium), th::TEXT, 0.0, Some(r.width() - 120.0));
        text(&p, pos2(cov.right() + 14.0, cov.center().y + 3.0), Align2::LEFT_TOP, &t.artist, f(13.5, Fam::Body), th::MUTED, 0.0, Some(r.width() - 120.0));
        p.line_segment([pos2(r.left(), r.top() + 90.0), pos2(r.right(), r.top() + 90.0)], Stroke::new(1.0, th::LINE));
        let mut chosen: Option<&str> = None;
        let mut inside = false;
        for (i, (key, name)) in items.iter().enumerate() {
            let row = Rect::from_min_size(pos2(r.left(), r.top() + 92.0 + i as f32 * row_h), vec2(r.width(), row_h));
            let rresp = click(ui, row, ("m-sheet-row", i));
            if rresp.is_pointer_button_down_on() {
                p.rect_filled(row, CornerRadius::ZERO, th::CARD_HI);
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
            text(&p, pos2(row.left() + M + 10.0, row.center().y), Align2::CENTER_CENTER, glyph, f(18.0, Fam::Body), th::MUTED, 0.0, None);
            text(&p, pos2(row.left() + M + 36.0, row.center().y), Align2::LEFT_CENTER, name, f(15.5, Fam::Body), th::TEXT, 0.0, Some(r.width() - 90.0));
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
    p.rect_filled(r, CornerRadius { nw: 20, ne: 20, sw: 0, se: 0 }, th::CARD);
    p.rect_filled(Rect::from_center_size(pos2(r.center().x, r.top() + 10.0), vec2(40.0, 4.0)), CornerRadius::same(2), th::DIM);
    text(&p, pos2(r.left() + M, r.top() + 40.0), Align2::LEFT_CENTER, &pk.title, f(17.0, Fam::Display), th::TEXT, -0.3, None);
    let mut picked = None;
    let mut on_sheet = false;
    for (i, o) in pk.options.iter().enumerate() {
        let row = Rect::from_min_size(pos2(r.left(), r.top() + 64.0 + i as f32 * row_h), vec2(r.width(), row_h));
        if row.top() > r.bottom() {
            break;
        }
        let rr = click(ui, row, ("m-pick", i));
        if rr.is_pointer_button_down_on() {
            p.rect_filled(row, CornerRadius::ZERO, th::CARD_HI);
            on_sheet = true;
        }
        let sel = i == pk.selected;
        text(&p, pos2(row.left() + M, row.center().y), Align2::LEFT_CENTER, o, f(15.5, if sel { Fam::Medium } else { Fam::Body }), if sel { th::accent() } else { th::TEXT }, 0.0, Some(r.width() - 90.0));
        if sel {
            let c = pos2(row.right() - M - 8.0, row.center().y);
            p.add(Shape::line(vec![c + vec2(-7.0, 0.0), c + vec2(-2.0, 5.0), c + vec2(7.0, -6.0)], Stroke::new(2.2, th::accent())));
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
    p.rect_filled(r, CornerRadius::same(14), if on { th::accent() } else { th::FAINT });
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
        text(&p, pos2(r.left() + M + 4.0, r.bottom() - 8.0), Align2::LEFT_BOTTOM, &heading.to_uppercase(), f(11.0, Fam::MonoMed), th::MUTED, 1.8, None);
        Self { ui, p, rows: vec![], w }
    }

    /// A row: label (+ hint) on the left; returns its rect and response.
    fn row(&mut self, label_s: &str, hint: &str, key: &str) -> (Rect, Response) {
        let h = if hint.is_empty() { 54.0 } else { 66.0 };
        let (r, _) = self.ui.allocate_exact_size(vec2(self.w, h), Sense::hover());
        let card = Rect::from_min_max(pos2(r.left() + M, r.top()), pos2(r.right() - M, r.bottom()));
        let resp = click(self.ui, card, ("m-set", key));
        self.rows.push(card);
        // card background drawn per row; rounded only at the group's ends (fixed in `end`)
        self.p.rect_filled(card, CornerRadius::ZERO, if resp.is_pointer_button_down_on() { th::CARD_HI } else { th::CARD });
        let tx = card.left() + 16.0;
        let tw = card.width() * 0.62;
        if hint.is_empty() {
            text(&self.p, pos2(tx, card.center().y), Align2::LEFT_CENTER, label_s, f(15.0, Fam::Body), th::TEXT, 0.0, Some(tw));
        } else {
            text(&self.p, pos2(tx, card.center().y - 1.0), Align2::LEFT_BOTTOM, label_s, f(15.0, Fam::Body), th::TEXT, 0.0, Some(tw));
            text(&self.p, pos2(tx, card.center().y + 3.0), Align2::LEFT_TOP, hint, f(12.5, Fam::Body), th::MUTED, 0.0, Some(card.width() - 90.0));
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
        chevron(&self.p, pos2(card.right() - 18.0, card.center().y), 11.0, "right", th::DIM);
        let v = options.get(selected).copied().unwrap_or("");
        text(&self.p, pos2(card.right() - 34.0, card.center().y), Align2::RIGHT_CENTER, v, f(14.5, Fam::Body), th::MUTED, 0.0, Some(card.width() * 0.4));
        if resp.clicked() {
            open_picker(self.ui, key, label_s, options, selected);
        }
    }

    fn link(&mut self, label_s: &str, hint: &str, key: &str, danger: bool) -> bool {
        let (card, resp) = self.row(label_s, hint, key);
        if danger {
            // repaint the label in red
            self.p.rect_filled(Rect::from_min_max(card.min + vec2(10.0, 8.0), pos2(card.left() + card.width() * 0.7, card.bottom() - 8.0)), CornerRadius::ZERO, if resp.is_pointer_button_down_on() { th::CARD_HI } else { th::CARD });
            text(&self.p, pos2(card.left() + 16.0, card.center().y), Align2::LEFT_CENTER, label_s, f(15.0, Fam::Body), th::RED, 0.0, None);
        } else {
            chevron(&self.p, pos2(card.right() - 18.0, card.center().y), 11.0, "right", th::DIM);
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
            mesh.colored_vertex(corner, th::BG);
            for k in 0..=n {
                let a = k as f32 / n as f32 * std::f32::consts::FRAC_PI_2;
                let pt = center + vec2(-sx * r * a.cos(), -sy * r * a.sin());
                mesh.colored_vertex(pt, th::BG);
            }
            for k in 0..n {
                mesh.add_triangle(start, start + 1 + k, start + 2 + k);
            }
            let _ = sq;
            self.p.add(Shape::mesh(mesh));
        }
        for w in self.rows.windows(2) {
            let y = w[0].bottom();
            self.p.line_segment([pos2(w[0].left() + 16.0, y), pos2(w[0].right(), y)], Stroke::new(1.0, th::LINE));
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

    {
        let mut g = Group::new(ui, "Look");
        // accent swatches
        let (card, _) = g.row("Accent colour", "", "accent");
        let accents = crate::theme::ACCENTS;
        let mut x = card.right() - 22.0;
        for (i, (_, c)) in accents.iter().enumerate().rev() {
            let center = pos2(x, card.center().y);
            let resp = click(g.ui, Rect::from_center_size(center, vec2(30.0, 40.0)), ("m-acc", i));
            g.p.circle_filled(center, 10.0, *c);
            if app.settings.accent == i {
                g.p.circle_stroke(center, 13.5, Stroke::new(1.6, th::TEXT));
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
        text(ui.painter(), pos2(hr.left() + M + 4.0, hr.bottom() - 8.0), Align2::LEFT_BOTTOM, "ASCII STYLE", f(11.0, Fam::MonoMed), th::MUTED, 1.8, None);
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
                p.rect_stroke(c.expand(2.0), CornerRadius::same(12), Stroke::new(2.0, th::accent()), StrokeKind::Outside);
            }
            text(&p, pos2(c.center().x, c.bottom() + 6.0), Align2::CENTER_TOP, name, f(11.5, Fam::Medium), if active { th::accent() } else { th::MUTED }, 0.0, Some(tile + gap));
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
    ui.painter().rect_filled(r, CornerRadius::same(10), th::BG);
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
            .hint_text(egui::RichText::new(hint).color(th::DIM).font(f(14.5, Fam::Body)))
            .font(f(14.5, Fam::Body))
            .text_color(th::TEXT)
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
        let g = th::layout_wrap(&p, "Import from Spotify", f(28.0, Fam::Display), th::TEXT, -1.0, inner, 2, Some(30.0));
        let (r, _) = ui.allocate_exact_size(vec2(w, g.size().y + 8.0), Sense::hover());
        p.galley(pos2(r.left() + M, r.top()), g, th::TEXT);
        let g2 = th::layout_wrap(&p, "Songs are matched on YouTube Music and added to your Liked songs.", f(14.0, Fam::Body), th::MUTED, 0.0, inner, 3, None);
        let (r2, _) = ui.allocate_exact_size(vec2(w, g2.size().y + 18.0), Sense::hover());
        p.galley(pos2(r2.left() + M, r2.top() + 4.0), g2, th::MUTED);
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
        let g = th::layout_wrap(&p, &sub, f(13.0, Fam::Body), th::MUTED, 0.0, inner - 32.0, 4, None);
        let h = 70.0 + g.size().y + 24.0;
        let (r, _) = ui.allocate_exact_size(vec2(w, h + 12.0), Sense::hover());
        let c = Rect::from_min_size(pos2(r.left() + M, r.top()), vec2(inner, h));
        p.rect_filled(c, CornerRadius::same(14), th::CARD);
        text(&p, c.min + vec2(16.0, 16.0), Align2::LEFT_TOP, &head, f(16.0, Fam::Medium), if matches!(phase, Phase::Failed(_)) { th::RED } else { th::TEXT }, 0.0, Some(inner - 110.0));
        p.galley(c.min + vec2(16.0, 42.0), g, th::MUTED);
        let bar = Rect::from_min_size(pos2(c.left() + 16.0, c.bottom() - 18.0), vec2(inner - 32.0, 4.0));
        p.rect_filled(bar, CornerRadius::same(2), th::FAINT);
        p.rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * frac, 4.0)), CornerRadius::same(2), th::accent());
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
                text(&p, pos2(rr.left() + M, rr.center().y), Align2::LEFT_CENTER, &s, f(14.0, Fam::Body), th::MUTED, 0.0, Some(inner));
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
        let g = th::layout_wrap(&p, help, f(13.0, Fam::Body), th::MUTED, 0.0, inner - 32.0, 8, None);
        let h = 54.0 + g.size().y + 14.0 + body_h + 16.0;
        let (r, _) = ui.allocate_exact_size(vec2(w, h + 12.0), Sense::hover());
        let c = Rect::from_min_size(pos2(r.left() + M, r.top()), vec2(inner, h));
        p.rect_filled(c, CornerRadius::same(14), th::CARD);
        text(&p, c.min + vec2(16.0, 18.0), Align2::LEFT_TOP, n, f(12.0, Fam::MonoMed), th::accent(), 0.0, None);
        text(&p, c.min + vec2(42.0, 16.0), Align2::LEFT_TOP, head, f(16.0, Fam::Medium), th::TEXT, 0.0, Some(inner - 58.0));
        p.galley(c.min + vec2(16.0, 50.0), g.clone(), th::MUTED);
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
