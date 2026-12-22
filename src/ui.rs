//! All drawing. Mostly hand-painted so it can look like the design:
//! flat dark panels, bold Inter headlines, mono labels and ASCII everywhere
//! (covers, progress bars, volume, visualizer, bracket buttons).

use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, Id, Key, Pos2, Rect, Response, Sense, Shape,
    Stroke, StrokeKind, Ui, pos2, vec2,
};

use crate::art;
use crate::theme::{self as th, Fam, f, label, text, text_wrap};
use crate::track::{Album, Track, fmt_clock};
use crate::{AlbumView, App, LyricsState, NpTab, Repeat, Scrub, SearchTab, State, View};

const BAR_H: f32 = 88.0;

// Page margin, picked each frame from the window width (see `draw`).
thread_local! {
    static PAD_V: std::cell::Cell<f32> = const { std::cell::Cell::new(32.0) };
}
fn pad() -> f32 {
    PAD_V.with(|p| p.get())
}

/// Sidebar width for a window this wide: full, slim, or icons only.
fn sidebar_w(w: f32) -> f32 {
    if w >= 1180.0 {
        232.0
    } else if w >= 900.0 {
        200.0
    } else {
        68.0
    }
}

/// How many tiles of at least `min` wide fit in `inner` with `gap` between.
fn grid_cols(inner: f32, min: f32, gap: f32, max: usize) -> (usize, f32) {
    let cols = (((inner + gap) / (min + gap)).floor() as usize).clamp(2, max);
    (cols, ((inner - gap * (cols - 1) as f32) / cols as f32).max(40.0))
}

mod mobile;

/// Is the phone layout in use?
pub fn is_mobile() -> bool {
    mobile::wanted()
}
mod motion;

pub fn draw(app: &mut App, ui: &mut Ui) {
    if mobile::wanted() {
        mobile::draw(app, ui);
        return;
    }
    let win_w = ui.max_rect().width();
    PAD_V.with(|p| p.set(if win_w < 760.0 { 16.0 } else if win_w < 1100.0 { 24.0 } else { 32.0 }));
    keyboard(app, ui);

    // a Spotify export dropped on the window: import it
    let dropped = ui.input(|i| i.raw.dropped_files.iter().find_map(|f| { let p = f.path(); (!p.as_os_str().is_empty()).then(|| p.to_path_buf()) }));
    if let Some(p) = dropped {
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if matches!(ext.as_str(), "json" | "csv" | "txt") {
            app.import_path = p.display().to_string();
            app.start_import(crate::spotify::Source::File(p));
            app.now_view = false;
            if !matches!(app.view, View::Import) {
                app.go(View::Import);
            }
        }
    }

    if app.now_view && app.now.is_some() {
        egui::CentralPanel::no_frame().show(ui, |ui| now_playing(app, ui));
        return;
    }

    egui::Panel::bottom("player")
        .exact_size(BAR_H)
        .frame(egui::Frame::new().fill(th::BAR))
        .show(ui, |ui| player_bar(app, ui));
    egui::Panel::left("sidebar")
        .exact_size(sidebar_w(win_w))
        .resizable(false)
        .frame(egui::Frame::new().fill(th::SIDEBAR))
        .show(ui, |ui| sidebar(app, ui));
    egui::CentralPanel::no_frame()
        .frame(egui::Frame::new().fill(th::BG))
        .show(ui, |ui| main_area(app, ui));
}

// ---------- keyboard & mouse buttons ----------

fn keyboard(app: &mut App, ui: &mut Ui) {
    let typing = ui.ctx().memory(|m| m.focused().is_some());
    let i = ui.input(|i| i.clone());

    if i.key_pressed(Key::F11) {
        app.toggle_fullscreen();
    }
    if i.pointer.button_pressed(egui::PointerButton::Extra1) {
        app.go_back();
    }
    // the phone's back button
    if i.key_pressed(Key::BrowserBack) {
        if typing {
            ui.ctx().memory_mut(|m| m.request_focus(Id::NULL));
        } else if app.suggest.open {
            app.suggest.open = false;
        } else if app.can_back() {
            app.go_back();
        } else {
            #[cfg(target_os = "android")]
            crate::platform::move_to_back();
        }
        return;
    }
    if i.pointer.button_pressed(egui::PointerButton::Extra2) {
        app.go_forward();
    }
    if typing {
        finish_scrub(app);
        if i.key_pressed(Key::Escape) {
            app.suggest.open = false;
            ui.ctx().memory_mut(|m| m.request_focus(Id::NULL));
        }
        return;
    }
    if i.key_pressed(Key::Space) {
        app.toggle_pause();
    }
    if i.key_pressed(Key::Slash) {
        app.now_view = false;
        app.focus_search = true;
    }
    if i.key_pressed(Key::Escape) {
        if app.suggest.open {
            app.suggest.open = false;
        } else if app.now_view {
            app.now_view = false;
        } else if app.is_fullscreen() {
            app.toggle_fullscreen();
        }
    }
    // Up / down: volume.
    let vstep = app.settings.volume_step as f32 / 100.0;
    if i.key_pressed(Key::ArrowUp) {
        app.change_volume(vstep);
        app.lib.save();
    }
    if i.key_pressed(Key::ArrowDown) {
        app.change_volume(-vstep);
        app.lib.save();
    }

    // Left / right: tap to jump, hold to scrub.
    let dir = if i.key_down(Key::ArrowRight) {
        1.0
    } else if i.key_down(Key::ArrowLeft) {
        -1.0
    } else {
        0.0
    };
    let same = app.scrub.as_ref().is_some_and(|s| s.dir == dir);
    if dir != 0.0 && same {
        let step = app.settings.seek_step as f32;
        let total = app.duration.map(|d| d.as_secs_f32()).unwrap_or(0.0);
        let pos = app.position().as_secs_f32();
        if let Some(s) = app.scrub.as_mut() {
            let held = s.since.elapsed().as_secs_f32();
            if held > 0.35 && total > 0.0 {
                // Faster the longer you hold.
                let speed = step * (3.0 + (held - 0.35) * 5.0).min(24.0);
                let base = s.preview.unwrap_or(pos);
                let p = (base + dir * speed * i.stable_dt.min(0.1)).clamp(0.0, (total - 2.0).max(0.0));
                s.preview = Some(p);
                app.seek_drag = Some(p);
            }
        }
    } else {
        finish_scrub(app);
        if dir != 0.0 && app.state == State::Playing {
            app.scrub = Some(Scrub { dir, since: Instant::now(), preview: None });
        }
    }
}

fn finish_scrub(app: &mut App) {
    if let Some(s) = app.scrub.take() {
        match s.preview {
            Some(p) => {
                app.seek_drag = None;
                app.seek(Duration::from_secs_f32(p));
            }
            None => {
                let step = app.settings.seek_step as f32;
                app.seek_by(s.dir * step);
            }
        }
    }
}

// ---------- small building blocks ----------

fn click(ui: &Ui, rect: Rect, id: impl std::hash::Hash + std::fmt::Debug) -> Response {
    let r = ui.interact(rect, ui.scope_id().with(id), Sense::click());
    if r.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    r
}

/// Something you can drag (seek bar, volume): open hand, closed while dragging.
fn drag(ui: &Ui, rect: Rect, id: impl std::hash::Hash + std::fmt::Debug) -> Response {
    let r = ui.interact(rect, ui.scope_id().with(id), Sense::click_and_drag());
    if r.dragged() || r.is_pointer_button_down_on() {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    } else if r.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::Grab);
    }
    r
}

/// The playing song's colour (falls back to the app accent).
fn song_accent(app: &App) -> Color32 {
    app.now.as_ref().map(|t| th::palette_for(&t.id).accent).unwrap_or_else(th::accent)
}

fn tip(ui: &Ui, resp: &Response, s: &str) {
    if resp.hovered() {
        egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), resp.id, egui::PopupAnchor::Pointer).show(|ui| {
            ui.label(egui::RichText::new(s).font(f(12.0, Fam::Mono)));
        });
    }
}

/// "[ label ]" button in mono, optionally outlined.
fn bracket(ui: &Ui, painter: &egui::Painter, pos: Pos2, s: &str, color: Color32, outline: bool, id: &str) -> (Rect, bool) {
    let font = f(12.5, Fam::MonoMed);
    let txt = format!("[ {s} ]");
    let pad = if outline { vec2(28.0, 20.0) } else { vec2(0.0, 6.0) };
    let size = th::measure(painter, &txt, font.clone(), 0.0) + pad;
    let rect = Rect::from_min_size(pos, size);
    let r = click(ui, rect, id);
    let c = if r.hovered() { th::TEXT } else { color };
    if outline {
        painter.rect_stroke(rect, CornerRadius::same(2), Stroke::new(1.0, if r.hovered() { th::MUTED } else { th::FAINT }), StrokeKind::Inside);
    }
    text(painter, rect.center(), Align2::CENTER_CENTER, &txt, font, c, 0.0, None);
    (rect, r.clicked())
}

/// Same as [`bracket`] but anchored at its right edge.
fn bracket_right(ui: &Ui, painter: &egui::Painter, right_center: Pos2, s: &str, color: Color32, outline: bool, id: &str) -> (Rect, bool) {
    let font = f(12.5, Fam::MonoMed);
    let pad = if outline { vec2(28.0, 20.0) } else { vec2(0.0, 6.0) };
    let size = th::measure(painter, &format!("[ {s} ]"), font, 0.0) + pad;
    bracket(ui, painter, pos2(right_center.x - size.x, right_center.y - size.y / 2.0), s, color, outline, id)
}

/// A square ASCII cover on its palette background.
fn cover(app: &App, painter: &egui::Painter, rect: Rect, id: &str, url: impl FnOnce() -> String, tag: Option<&str>) {
    let pal = th::palette_for(id);
    let c = app.art.get(id, url);
    // full colour: a dark tile in the cover's own tint, so its colours pop
    let bg = match &c {
        Some(c) if art::full_colour() => c.tile_colour(),
        _ => pal.bg,
    };
    painter.rect_filled(rect, CornerRadius::same(2), bg);
    let inset = rect.width() * if tag.is_some() { 0.16 } else { 0.08 };
    let cols = if rect.width() < 100.0 { (rect.width() / 4.0) as usize } else { (rect.width() / 6.8) as usize }.clamp(9, 44);
    art::paint(painter, rect.shrink(inset), c.as_deref(), art::hash(id), cols, pal.ink, &Fam::Mono.family());
    if let Some(tag) = tag {
        let size = (rect.width() * 0.055).clamp(8.0, 11.0);
        text(painter, rect.min + vec2(10.0, 10.0), Align2::LEFT_TOP, &tag.to_uppercase(), f(size, Fam::MonoMed), pal.ink, 1.6, None);
    }
}

fn cover_tile(app: &App, painter: &egui::Painter, rect: Rect, t: &Track, tag: Option<&str>) {
    cover(app, painter, rect, &t.id, || t.cover_url(), tag);
}

fn album_tile(app: &App, painter: &egui::Painter, rect: Rect, a: &Album, tag: Option<&str>) {
    cover(app, painter, rect, &a.browse_id, || a.cover_url(), tag);
}

fn icon_play(painter: &egui::Painter, c: Pos2, s: f32, color: Color32) {
    let pts = vec![c + vec2(-s * 0.38, -s * 0.5), c + vec2(s * 0.55, 0.0), c + vec2(-s * 0.38, s * 0.5)];
    painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
}
fn icon_pause(painter: &egui::Painter, c: Pos2, s: f32, color: Color32) {
    let w = s * 0.24;
    for dx in [-s * 0.24, s * 0.24] {
        painter.rect_filled(Rect::from_center_size(c + vec2(dx, 0.0), vec2(w, s)), CornerRadius::same(1), color);
    }
}
fn icon_skip(painter: &egui::Painter, c: Pos2, s: f32, color: Color32, forward: bool) {
    let d = if forward { 1.0 } else { -1.0 };
    let pts = vec![c + vec2(-s * 0.4 * d, -s * 0.45), c + vec2(s * 0.3 * d, 0.0), c + vec2(-s * 0.4 * d, s * 0.45)];
    painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
    painter.rect_filled(Rect::from_center_size(c + vec2(s * 0.42 * d, 0.0), vec2(s * 0.14, s * 0.9)), CornerRadius::ZERO, color);
}
fn icon_shuffle(painter: &egui::Painter, c: Pos2, s: f32, color: Color32) {
    let st = Stroke::new(1.6, color);
    let (l, r, t, b) = (c.x - s * 0.5, c.x + s * 0.5, c.y - s * 0.32, c.y + s * 0.32);
    painter.line_segment([pos2(l, t), pos2(r, b)], st);
    painter.line_segment([pos2(l, b), pos2(r, t)], st);
    let h = s * 0.22;
    for (y, dir) in [(t, 1.0), (b, -1.0)] {
        painter.line_segment([pos2(r - h, y), pos2(r, y)], st);
        painter.line_segment([pos2(r, y), pos2(r, y + h * dir)], st);
    }
}
fn icon_repeat(painter: &egui::Painter, c: Pos2, s: f32, color: Color32, one: bool) {
    let st = Stroke::new(1.6, color);
    let r = Rect::from_center_size(c, vec2(s, s * 0.6));
    painter.rect_stroke(r, CornerRadius::same(4), st, StrokeKind::Middle);
    let a = pos2(r.right() - 4.0, r.top());
    painter.line_segment([a + vec2(-3.0, -3.0), a], st);
    painter.line_segment([a + vec2(-3.0, 3.0), a], st);
    if one {
        painter.circle_filled(r.right_top() + vec2(2.0, -2.0), 5.5, th::accent());
        text(painter, r.right_top() + vec2(2.0, -2.0), Align2::CENTER_CENTER, "1", f(8.0, Fam::MonoMed), Color32::BLACK, 0.0, None);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Nav {
    Home,
    Search,
    Liked,
    Downloads,
    History,
    Import,
    Settings,
}

fn nav_icon(painter: &egui::Painter, c: Pos2, which: Nav, color: Color32) {
    let st = Stroke::new(1.5, color);
    match which {
        Nav::Home => {
            painter.add(Shape::line(vec![c + vec2(-7.0, -1.0), c + vec2(0.0, -7.0), c + vec2(7.0, -1.0)], st));
            painter.rect_stroke(Rect::from_min_max(c + vec2(-5.0, -2.0), c + vec2(5.0, 7.0)), CornerRadius::ZERO, st, StrokeKind::Middle);
        }
        Nav::Search => {
            painter.circle_stroke(c + vec2(-1.5, -1.5), 5.0, st);
            painter.line_segment([c + vec2(2.2, 2.2), c + vec2(6.5, 6.5)], st);
        }
        Nav::Liked => {
            for dx in [-6.0, -2.5] {
                painter.line_segment([c + vec2(dx, -7.0), c + vec2(dx, 7.0)], st);
            }
            painter.line_segment([c + vec2(1.0, -6.0), c + vec2(6.0, 7.0)], st);
        }
        Nav::Downloads => {
            painter.line_segment([c + vec2(0.0, -7.0), c + vec2(0.0, 3.0)], st);
            painter.add(Shape::line(vec![c + vec2(-4.0, -1.0), c + vec2(0.0, 3.0), c + vec2(4.0, -1.0)], st));
            painter.line_segment([c + vec2(-6.0, 7.0), c + vec2(6.0, 7.0)], st);
        }
        Nav::History => {
            painter.circle_stroke(c, 6.5, st);
            painter.add(Shape::line(vec![c + vec2(0.0, -4.0), c, c + vec2(3.0, 2.0)], st));
        }
        Nav::Import => {
            // an arrow coming into a box
            painter.add(Shape::line(vec![c + vec2(-3.0, -7.0), c + vec2(-7.0, -7.0), c + vec2(-7.0, 7.0), c + vec2(7.0, 7.0), c + vec2(7.0, 3.0)], st));
            painter.line_segment([c + vec2(7.0, -7.0), c + vec2(-1.0, 1.0)], st);
            painter.add(Shape::line(vec![c + vec2(-1.0, -4.0), c + vec2(-1.0, 1.0), c + vec2(4.0, 1.0)], st));
        }
        Nav::Settings => {
            painter.circle_stroke(c, 3.0, st);
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::TAU / 8.0;
                let d = vec2(a.cos(), a.sin());
                painter.line_segment([c + d * 5.0, c + d * 7.5], st);
            }
        }
    }
}

fn nav_of(v: &View) -> Option<Nav> {
    Some(match v {
        View::Home => Nav::Home,
        View::Search(_) => Nav::Search,
        View::Liked => Nav::Liked,
        View::Downloads => Nav::Downloads,
        View::History => Nav::History,
        View::Settings => Nav::Settings,
        View::Import => Nav::Import,
        _ => return None,
    })
}

fn go_nav(app: &mut App, n: Nav) {
    match n {
        Nav::Home => app.go(View::Home),
        Nav::Search => {
            app.focus_search = true;
            if !matches!(app.view, View::Search(_)) {
                app.go(View::Search(crate::SearchView {
                    query: String::new(),
                    req: 0,
                    loading: false,
                    songs: vec![],
                    albums: vec![],
                    albums_loading: false,
                    tab: SearchTab::Songs,
                }));
            }
        }
        Nav::Liked => app.go(View::Liked),
        Nav::Downloads => app.go(View::Downloads),
        Nav::History => app.go(View::History),
        Nav::Settings => app.go(View::Settings),
        Nav::Import => app.go(View::Import),
    }
}

// ---------- right-click menu ----------

/// What a song row was showing, so the menu can offer the right extras.
#[derive(Clone, Copy, PartialEq)]
enum RowKind {
    Normal,
    Downloads,
    Queue(usize),
}

fn track_menu(app: &mut App, ui: &mut Ui, t: &Track, list: &[Track], idx: usize, kind: RowKind) {
    ui.set_min_width(210.0);
    let item = |ui: &mut Ui, s: &str| -> bool {
        let r = ui.add(egui::Button::new(egui::RichText::new(s).font(f(13.5, Fam::Body))).frame(false).min_size(vec2(200.0, 26.0)));
        if r.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        r.clicked()
    };
    if item(ui, "▶  Play") {
        app.play_at(list.to_vec(), idx);
        ui.close();
    }
    if item(ui, "↳  Play next") {
        app.play_next(t);
        ui.close();
    }
    if item(ui, "+  Add to queue") {
        app.add_to_queue(t);
        ui.close();
    }
    if let RowKind::Queue(i) = kind {
        if item(ui, "−  Remove from queue") {
            app.remove_from_queue(i);
            ui.close();
        }
    }
    ui.separator();
    let liked = app.lib.is_liked(&t.id);
    if item(ui, if liked { "♥  Remove from liked" } else { "♡  Like" }) {
        app.toggle_like(t);
        ui.close();
    }
    match app.lib.local_file(&t.id) {
        Some(p) => {
            if item(ui, "⌕  Show in folder") {
                crate::settings::reveal(&p);
                ui.close();
            }
            if kind == RowKind::Downloads && item(ui, "×  Delete download") {
                app.delete_download(t);
                ui.close();
            }
        }
        None => {
            if !t.id.starts_with("file:") && item(ui, "↓  Download") {
                app.download(t);
                ui.close();
            }
        }
    }
    ui.separator();
    if (t.album_id.is_some() || t.album.is_some()) && item(ui, "◎  Go to album") {
        app.open_album_of(t);
        ui.close();
    }
    if !t.artist.is_empty() && item(ui, "⌕  Search artist") {
        let a = t.artist.clone();
        app.start_search(&a);
        ui.close();
    }
    if !t.id.starts_with("file:") && item(ui, "⧉  Copy link") {
        ui.ctx().copy_text(t.watch_url());
        app.set_status("link copied");
        ui.close();
    }
}

// ---------- sidebar ----------

fn sidebar(app: &mut App, ui: &mut Ui) {
    let rect = ui.max_rect();
    let painter = ui.painter().clone();
    painter.line_segment([rect.right_top(), rect.right_bottom()], Stroke::new(1.0, th::LINE));
    // narrow windows get an icons-only sidebar
    let compact = rect.width() < 120.0;

    let logo = if compact {
        Rect::from_center_size(pos2(rect.center().x, rect.top() + 42.0), vec2(36.0, 36.0))
    } else {
        Rect::from_min_size(rect.min + vec2(18.0, 24.0), vec2(42.0, 42.0))
    };
    match &app.logo {
        Some(tex) => {
            painter.image(tex.id(), logo, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        None => art::paint(&painter, logo, None, 0, 11, th::accent(), &Fam::MonoMed.family()),
    }
    if !compact {
        text(&painter, pos2(logo.right() + 10.0, logo.center().y), Align2::LEFT_CENTER, "tunebox", f(24.0, Fam::Display), th::TEXT, -0.8, Some(rect.width() - 90.0));
    }

    // tighter spacing in short windows so nothing runs into Settings
    let first = rect.top() + if rect.height() < 480.0 { 80.0 } else { 96.0 };
    let step = ((rect.bottom() - first - 60.0) / 6.8).clamp(30.0, 44.0);
    let item_h = (step - 2.0).min(40.0);
    let current = nav_of(&app.view);
    let nav_item = |app: &mut App, ui: &Ui, y: f32, n: Nav, name: &str| {
        let r = if compact {
            Rect::from_center_size(pos2(rect.center().x, y + item_h / 2.0), vec2(44.0, item_h))
        } else {
            Rect::from_min_size(pos2(rect.left() + 16.0, y), vec2(rect.width() - 32.0, item_h))
        };
        let resp = click(ui, r, ("nav", n));
        let active = current == Some(n);
        if active || resp.hovered() {
            painter.rect_filled(r, CornerRadius::same(6), if active { th::CARD } else { th::BG });
        }
        let col = if active || resp.hovered() { th::TEXT } else { th::MUTED };
        if compact {
            nav_icon(&painter, r.center(), n, col);
            tip(ui, &resp, name);
        } else {
            nav_icon(&painter, pos2(r.left() + 22.0, r.center().y), n, col);
            text(&painter, pos2(r.left() + 44.0, r.center().y), Align2::LEFT_CENTER, name, f(15.0, if active { Fam::Medium } else { Fam::Body }), col, 0.0, Some(r.width() - 52.0));
        }
        if resp.clicked() {
            go_nav(app, n);
        }
    };

    let mut y = first;
    nav_item(app, ui, y, Nav::Home, "Home");
    y += step;
    nav_item(app, ui, y, Nav::Search, "Search");
    y += step + if step < 36.0 { 6.0 } else { 14.0 };
    if compact {
        painter.line_segment([pos2(rect.left() + 18.0, y - 6.0), pos2(rect.right() - 18.0, y - 6.0)], Stroke::new(1.0, th::LINE));
        y += 4.0;
    } else {
        label(&painter, pos2(rect.left() + 24.0, y), Align2::LEFT_TOP, "your music", th::DIM);
        y += 26.0;
    }
    let liked = if compact { "Liked songs".to_string() } else { format!("Liked songs  {}", app.lib.liked.len()) };
    nav_item(app, ui, y, Nav::Liked, &liked);
    y += step;
    let dls = if compact { "Downloads".to_string() } else { format!("Downloads  {}", app.lib.downloads.len()) };
    nav_item(app, ui, y, Nav::Downloads, &dls);
    y += step;
    nav_item(app, ui, y, Nav::History, "Recently played");
    y += step;
    nav_item(app, ui, y, Nav::Import, "Import from Spotify");
    y += step;

    nav_item(app, ui, (rect.bottom() - 24.0 - item_h).max(y + 4.0), Nav::Settings, "Settings");

    if !compact && !app.status.is_empty() && app.status_at.elapsed() < Duration::from_secs(12) {
        let top = (y + 20.0).max(rect.bottom() - 170.0);
        if rect.bottom() - 76.0 - top > 30.0 {
            let r = Rect::from_min_max(pos2(rect.left() + 24.0, top), pos2(rect.right() - 20.0, rect.bottom() - 76.0));
            text_wrap(&painter.with_clip_rect(r), r.min, &format!("> {}", app.status), f(11.5, Fam::Mono), th::MUTED, 0.0, r.width(), 5, None);
        }
    }
}

// ---------- main area ----------

fn main_area(app: &mut App, ui: &mut Ui) {
    let full = ui.max_rect();
    let top = Rect::from_min_size(full.min, vec2(full.width(), 80.0));
    let body = Rect::from_min_max(pos2(full.left(), top.bottom()), full.max);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body));
    let salt = match &app.view {
        View::Search(s) => format!("search-{}", s.query),
        View::Album(a) => format!("album-{}", a.album.browse_id),
        View::List(t, _) => format!("list-{t}"),
        v => format!("{:?}", nav_of(v)),
    };
    egui::ScrollArea::vertical().id_salt(salt).auto_shrink(false).show(&mut child, |ui| match app.view.clone() {
        View::Home => home(app, ui),
        View::Search(s) => search_page(app, ui, s),
        View::Album(a) => album_page(app, ui, a),
        View::List(title, tracks) => {
            page_header(ui, &title, &format!("{} songs", tracks.len()));
            track_rows(app, ui, &tracks, "list", RowKind::Normal);
        }
        View::Liked => liked_page(app, ui),
        View::Downloads => downloads_page(app, ui),
        View::History => history_page(app, ui),
        View::Settings => settings_page(app, ui),
        View::Import => import_page(app, ui),
    });

    // drawn last so the suggestions dropdown sits above the page
    top_bar(app, ui, top);
}

fn top_bar(app: &mut App, ui: &mut Ui, rect: Rect) {
    let painter = ui.painter().clone();
    painter.rect_filled(rect, CornerRadius::ZERO, th::BG);
    let cy = rect.center().y + 6.0;
    for (i, (glyph, enabled)) in [("<", app.can_back()), (">", app.can_forward())].into_iter().enumerate() {
        let c = pos2(rect.left() + pad() + 18.0 + i as f32 * 44.0, cy);
        let r = Rect::from_center_size(c, vec2(36.0, 36.0));
        let resp = if enabled { click(ui, r, ("nav-arrow", i)) } else { ui.interact(r, ui.scope_id().with(("nav-off", i)), Sense::hover()) };
        painter.circle_filled(c, 18.0, if resp.hovered() && enabled { th::CARD_HI } else { th::CARD });
        text(&painter, c, Align2::CENTER_CENTER, glyph, f(15.0, Fam::MonoMed), if enabled { th::TEXT } else { th::DIM }, 0.0, None);
        if enabled {
            tip(ui, &resp, if i == 0 { "back" } else { "forward" });
        }
        if resp.clicked() && enabled {
            if i == 0 { app.go_back() } else { app.go_forward() }
        }
    }

    let show_fs = rect.width() > 700.0;
    let room = rect.width() - pad() * 2.0 - 104.0 - if show_fs { 190.0 } else { 40.0 };
    let pill = Rect::from_min_size(pos2(rect.left() + pad() + 104.0, cy - 22.0), vec2(room.clamp(150.0, 520.0), 44.0));
    painter.rect_filled(pill, CornerRadius::same(22), th::CARD);
    text(&painter, pos2(pill.left() + 20.0, pill.center().y), Align2::LEFT_CENTER, "/", f(16.0, Fam::MonoMed), th::accent(), 0.0, None);
    let edit_rect = Rect::from_min_max(pos2(pill.left() + 40.0, pill.top() + 11.0), pos2(pill.right() - 18.0, pill.bottom() - 9.0));
    let resp = ui.put(
        edit_rect,
        egui::TextEdit::singleline(&mut app.query)
            .id(Id::unique("search-box"))
            .frame(egui::Frame::NONE)
            .hint_text(egui::RichText::new(if pill.width() < 300.0 { "search" } else { "songs, artists, albums, yt links" }).color(th::DIM).font(f(14.5, Fam::Mono)))
            .font(f(14.5, Fam::Mono))
            .text_color(th::TEXT)
            .margin(egui::Margin::ZERO),
    );
    if app.focus_search {
        resp.request_focus();
        app.focus_search = false;
    }
    if resp.changed() {
        app.query_changed();
    }
    if resp.gained_focus() && !app.query.trim().is_empty() {
        app.suggest.open = true;
    }
    if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
        let q = app.query.clone();
        app.start_search(&q);
    }
    if matches!(&app.view, View::Search(s) if s.loading) {
        let t = app.started.elapsed().as_secs_f32();
        let frames = ["[=   ]", "[ =  ]", "[  = ]", "[   =]", "[  = ]", "[ =  ]"];
        text(&painter, pos2(pill.right() + 16.0, pill.center().y), Align2::LEFT_CENTER, frames[(t * 10.0) as usize % frames.len()], f(13.0, Fam::Mono), th::accent(), 0.0, None);
    }

    if show_fs {
        let fs = app.is_fullscreen();
        let (_, clicked) = bracket_right(ui, &painter, pos2(rect.right() - pad(), cy), if fs { "exit full screen" } else { "full screen" }, th::MUTED, false, "fs");
        if clicked {
            app.toggle_fullscreen();
        }
    }

    if app.suggest.open {
        suggestions(app, ui, pill);
    }
}

type Action = Box<dyn FnOnce(&mut App)>;

/// The dropdown under the search box while typing.
fn suggestions(app: &mut App, ui: &mut Ui, pill: Rect) {
    let q = app.query.trim().to_string();
    if q.is_empty() {
        app.suggest.open = false;
        return;
    }
    let local = app.local_matches(3);
    let texts: Vec<String> = app.suggest.texts.iter().filter(|t| !t.eq_ignore_ascii_case(&q)).take(5).cloned().collect();
    let songs: Vec<Track> = app.suggest.songs.iter().filter(|s| !local.iter().any(|l| l.id == s.id)).take(4).cloned().collect();
    let albums: Vec<Album> = app.suggest.albums.iter().take(2).cloned().collect();

    let w = pill.width().max(440.0);
    let text_h = 32.0;
    let row_h = 52.0;
    let mut h = 16.0 + text_h * (1 + texts.len()) as f32;
    for n in [songs.len(), albums.len(), local.len()] {
        if n > 0 {
            h += 30.0 + n as f32 * row_h;
        }
    }
    let area = Rect::from_min_size(pill.left_bottom() + vec2(0.0, 8.0), vec2(w, h));

    let mut action: Option<Action> = None;
    egui::Area::new(Id::unique("suggest-area"))
        .order(egui::Order::Foreground)
        .fixed_pos(area.min)
        .show(ui.ctx(), |ui| {
            let (r, _) = ui.allocate_exact_size(area.size(), Sense::hover());
            let p = ui.painter().clone();
            p.rect_filled(r.expand(1.0), CornerRadius::same(10), th::LINE);
            p.rect_filled(r, CornerRadius::same(10), th::CARD);
            let x = r.left() + 16.0;
            let mut y = r.top() + 8.0;

            let text_row = |ui: &Ui, y: f32, s: &str, prefix: &str, id: String| -> bool {
                let row = Rect::from_min_size(pos2(r.left() + 6.0, y), vec2(r.width() - 12.0, text_h));
                let resp = click(ui, row, id);
                if resp.hovered() {
                    p.rect_filled(row, CornerRadius::same(6), th::CARD_HI);
                }
                text(&p, pos2(x, row.center().y), Align2::LEFT_CENTER, prefix, f(13.0, Fam::Mono), th::accent(), 0.0, None);
                text(&p, pos2(x + 24.0, row.center().y), Align2::LEFT_CENTER, s, f(14.5, Fam::Body), th::TEXT, 0.0, Some(row.width() - 50.0));
                resp.clicked()
            };
            if text_row(ui, y, &format!("search “{q}”"), "/", "sg-q".into()) {
                let q = q.clone();
                action = Some(Box::new(move |a: &mut App| a.start_search(&q)));
            }
            y += text_h;
            for (i, t) in texts.iter().enumerate() {
                if text_row(ui, y, t, ">", format!("sg-t{i}")) {
                    let t = t.clone();
                    action = Some(Box::new(move |a: &mut App| a.start_search(&t)));
                }
                y += text_h;
            }

            for (title, list, key) in [("songs", &songs, "sg-s"), ("from your music", &local, "sg-l")] {
                if list.is_empty() {
                    continue;
                }
                label(&p, pos2(x, y + 10.0), Align2::LEFT_TOP, title, th::DIM);
                y += 30.0;
                for (i, t) in list.iter().enumerate() {
                    let row = Rect::from_min_size(pos2(r.left() + 6.0, y), vec2(r.width() - 12.0, row_h - 4.0));
                    let resp = click(ui, row, (key, i));
                    if resp.hovered() || resp.context_menu_opened() {
                        p.rect_filled(row, CornerRadius::same(6), th::CARD_HI);
                        app.preload(&[t.id.clone()], true);
                    }
                    cover_tile(app, &p, Rect::from_min_size(pos2(x - 6.0, row.top() + 4.0), vec2(40.0, 40.0)), t, None);
                    let tx = x + 46.0;
                    let tw = row.right() - tx - 60.0;
                    text(&p, pos2(tx, row.center().y - 1.0), Align2::LEFT_BOTTOM, &t.title, f(14.5, Fam::Medium), th::TEXT, 0.0, Some(tw));
                    text(&p, pos2(tx, row.center().y + 2.0), Align2::LEFT_TOP, &t.artist, f(12.5, Fam::Body), th::MUTED, 0.0, Some(tw));
                    if let Some(d) = t.duration_secs {
                        text(&p, pos2(row.right() - 10.0, row.center().y), Align2::RIGHT_CENTER, &fmt_clock(d), f(11.5, Fam::Mono), th::DIM, 0.0, None);
                    }
                    if resp.clicked() {
                        let list = list.to_vec();
                        action = Some(Box::new(move |a: &mut App| a.play_at(list, i)));
                    }
                    resp.context_menu(|ui| track_menu(app, ui, t, list, i, RowKind::Normal));
                    y += row_h;
                }
                if key == "sg-s" && !albums.is_empty() {
                    label(&p, pos2(x, y + 10.0), Align2::LEFT_TOP, "albums", th::DIM);
                    y += 30.0;
                    for (i, a) in albums.iter().enumerate() {
                        let row = Rect::from_min_size(pos2(r.left() + 6.0, y), vec2(r.width() - 12.0, row_h - 4.0));
                        let resp = click(ui, row, ("sg-a", i));
                        if resp.hovered() {
                            p.rect_filled(row, CornerRadius::same(6), th::CARD_HI);
                        }
                        album_tile(app, &p, Rect::from_min_size(pos2(x - 6.0, row.top() + 4.0), vec2(40.0, 40.0)), a, None);
                        let tx = x + 46.0;
                        let tw = row.right() - tx - 20.0;
                        text(&p, pos2(tx, row.center().y - 1.0), Align2::LEFT_BOTTOM, &a.title, f(14.5, Fam::Medium), th::TEXT, 0.0, Some(tw));
                        let sub = [a.kind.as_str(), a.artist.as_str(), a.year.as_str()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" · ");
                        text(&p, pos2(tx, row.center().y + 2.0), Align2::LEFT_TOP, &sub, f(12.5, Fam::Body), th::MUTED, 0.0, Some(tw));
                        if resp.clicked() {
                            let a = a.clone();
                            action = Some(Box::new(move |app: &mut App| app.open_album(a)));
                        }
                        y += row_h;
                    }
                }
            }
            // albums with no song suggestions
            if songs.is_empty() && !albums.is_empty() {
                label(&p, pos2(x, y + 10.0), Align2::LEFT_TOP, "albums", th::DIM);
                y += 30.0;
                for (i, a) in albums.iter().enumerate() {
                    let row = Rect::from_min_size(pos2(r.left() + 6.0, y), vec2(r.width() - 12.0, row_h - 4.0));
                    let resp = click(ui, row, ("sg-a2", i));
                    if resp.hovered() {
                        p.rect_filled(row, CornerRadius::same(6), th::CARD_HI);
                    }
                    album_tile(app, &p, Rect::from_min_size(pos2(x - 6.0, row.top() + 4.0), vec2(40.0, 40.0)), a, None);
                    text(&p, pos2(x + 46.0, row.center().y), Align2::LEFT_CENTER, &a.title, f(14.5, Fam::Medium), th::TEXT, 0.0, Some(row.width() - 80.0));
                    if resp.clicked() {
                        let a = a.clone();
                        action = Some(Box::new(move |app: &mut App| app.open_album(a)));
                    }
                    y += row_h;
                }
            }
        });

    if let Some(act) = action {
        app.suggest.open = false;
        ui.ctx().memory_mut(|m| m.request_focus(Id::NULL));
        act(app);
        return;
    }
    // Clicking anywhere else closes it.
    let clicked_outside = ui.input(|i| {
        i.pointer.primary_pressed() && i.pointer.interact_pos().is_some_and(|p| !area.contains(p) && !pill.contains(p))
    });
    if clicked_outside && !egui::Popup::is_any_open(ui.ctx()) {
        app.suggest.open = false;
    }
}

fn greeting() -> &'static str {
    use chrono::Timelike;
    match chrono::Local::now().hour() {
        5..=11 => "Good morning",
        12..=16 => "Good afternoon",
        17..=21 => "Good evening",
        _ => "Up late",
    }
}

fn home(app: &mut App, ui: &mut Ui) {
    let w = ui.available_width();
    let inner = w - pad() * 2.0;
    // narrow: the "jump back in" list goes under the hero card
    let stacked = inner < 800.0;
    let hero_h = if stacked { (inner * 0.55).clamp(230.0, 320.0) } else { (inner * 0.3).clamp(300.0, 380.0) };
    let jump_cols = if stacked && inner >= 560.0 { 2 } else { 1 };
    let jump_row_h = 64.0;
    let jump_h = if stacked { 36.0 + 4usize.div_ceil(jump_cols) as f32 * (jump_row_h + 10.0) } else { 0.0 };
    let (cols, tile) = grid_cols(inner, 150.0, 18.0, 6);
    let sections = app.recs.clone();
    let rows = sections.len().max(1);
    let head_h = if inner < 520.0 { 56.0 } else { 70.0 };
    let content_h = head_h + hero_h + 48.0 + jump_h + if stacked { 24.0 } else { 0.0 } + rows as f32 * (70.0 + tile + 76.0) + 40.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, content_h), Sense::hover());
    let painter = ui.painter_at(rect);
    let x0 = rect.left() + pad();
    let mut y = rect.top() + 4.0;

    let gsize = if inner < 520.0 { 28.0 } else { 38.0 };
    text(&painter, pos2(x0, y), Align2::LEFT_TOP, greeting(), f(gsize, Fam::Display), th::TEXT, -gsize * 0.036, Some(inner - 120.0));
    let (_, refresh) = bracket_right(ui, &painter, pos2(rect.right() - pad(), y + gsize * 0.58), if app.recs_loading { "refreshing…" } else { "refresh" }, th::MUTED, false, "recs-refresh");
    if refresh && !app.recs_loading {
        app.load_recs();
    }
    y += head_h;

    let side_w = if stacked { inner } else { (inner * 0.27).clamp(240.0, 360.0) };
    let hero = Rect::from_min_size(pos2(x0, y), vec2(if stacked { inner } else { inner - side_w - 20.0 }, hero_h));
    let featured = app.now.clone().or_else(|| app.lib.history.first().cloned());
    hero_card(app, ui, &painter, hero, featured.as_ref());

    let side = if stacked {
        Rect::from_min_size(pos2(x0, hero.bottom() + 28.0), vec2(inner, jump_h))
    } else {
        Rect::from_min_size(pos2(hero.right() + 20.0, y), vec2(side_w, hero_h))
    };
    label(&painter, side.min + vec2(0.0, 6.0), Align2::LEFT_TOP, "jump back in", th::MUTED);
    let recent: Vec<Track> = app.lib.history.iter().take(4).cloned().collect();
    let row_h = if stacked { jump_row_h } else { ((hero_h - 36.0) / 4.0 - 10.0).min(86.0) };
    let col_w = (side.width() - 12.0 * (jump_cols - 1) as f32) / jump_cols as f32;
    if recent.is_empty() {
        text_wrap(&painter, side.min + vec2(0.0, 40.0), "songs you play show up here.", f(14.0, Fam::Body), th::DIM, 0.0, side.width(), 3, None);
    }
    for (i, t) in recent.iter().enumerate() {
        let (cx, cy) = (i % jump_cols, i / jump_cols);
        let r = Rect::from_min_size(pos2(side.left() + cx as f32 * (col_w + 12.0), side.top() + 36.0 + cy as f32 * (row_h + 10.0)), vec2(col_w, row_h));
        let resp = click(ui, r, ("jump", i));
        painter.rect_filled(r, CornerRadius::same(2), if resp.hovered() { th::CARD_HI } else { th::CARD });
        if resp.hovered() {
            app.preload(&[t.id.clone()], true);
        }
        cover_tile(app, &painter, Rect::from_min_size(r.min, vec2(row_h, row_h)), t, None);
        let tx = r.left() + row_h + 16.0;
        let tw = r.right() - tx - 12.0;
        text(&painter, pos2(tx, r.center().y - 2.0), Align2::LEFT_BOTTOM, &t.title, f(15.5, Fam::Display), th::TEXT, -0.3, Some(tw));
        text(&painter, pos2(tx, r.center().y + 3.0), Align2::LEFT_TOP, &t.artist, f(13.5, Fam::Body), th::MUTED, 0.0, Some(tw));
        if resp.clicked() {
            app.play_at(recent.clone(), i);
        }
        resp.context_menu(|ui| track_menu(app, ui, t, &recent, i, RowKind::Normal));
    }
    y = if stacked { side.bottom() + 24.0 } else { y + hero_h } + 48.0;

    if sections.is_empty() {
        let msg = if app.recs_loading { "finding songs for you…" } else { "couldn't load recommendations — try [ refresh ] or search." };
        text_wrap(&painter, pos2(x0, y), msg, f(13.0, Fam::Mono), th::DIM, 0.0, inner, 2, None);
    }
    for (si, sec) in sections.iter().enumerate() {
        text(&painter, pos2(x0, y), Align2::LEFT_TOP, &sec.title, f(if inner < 520.0 { 20.0 } else { 24.0 }, Fam::Display), th::TEXT, -0.7, Some(inner - 120.0));
        if !sec.subtitle.is_empty() {
            label(&painter, pos2(x0, y + 34.0), Align2::LEFT_TOP, &sec.subtitle, th::DIM);
        }
        let sr = Rect::from_min_size(pos2(rect.right() - pad() - 100.0, y + 4.0), vec2(100.0, 22.0));
        let resp = click(ui, sr, ("showall", si));
        text(&painter, pos2(sr.right(), sr.center().y), Align2::RIGHT_CENTER, "show all →", f(12.5, Fam::Mono), if resp.hovered() { th::TEXT } else { th::MUTED }, 0.0, None);
        if resp.clicked() {
            app.go(View::List(sec.title.clone(), sec.tracks.clone()));
        }
        y += 70.0;
        let list: Vec<Track> = sec.tracks.iter().take(cols).cloned().collect();
        for (i, t) in list.iter().enumerate() {
            let r = Rect::from_min_size(pos2(x0 + i as f32 * (tile + 18.0), y), vec2(tile, tile));
            let full = Rect::from_min_size(r.min, vec2(tile, tile + 56.0));
            let resp = click(ui, full, ("pick", si, i));
            let r = r.translate(vec2(0.0, if resp.hovered() { -3.0 } else { 0.0 }));
            cover_tile(app, &painter, r, t, Some("song"));
            if resp.hovered() {
                app.preload(&[t.id.clone()], true);
                let c = r.right_bottom() - vec2(28.0, 28.0);
                painter.circle_filled(c, 18.0, th::TEXT);
                icon_play(&painter, c + vec2(1.5, 0.0), 13.0, Color32::BLACK);
            }
            text(&painter, pos2(r.left(), r.bottom() + 12.0), Align2::LEFT_TOP, &t.title, f(15.5, Fam::Display), th::TEXT, -0.3, Some(tile));
            text(&painter, pos2(r.left(), r.bottom() + 33.0), Align2::LEFT_TOP, &t.artist, f(13.5, Fam::Body), th::MUTED, 0.0, Some(tile));
            if resp.clicked() {
                app.play_at(sec.tracks.clone(), i);
            }
            resp.context_menu(|ui| track_menu(app, ui, t, &sec.tracks, i, RowKind::Normal));
        }
        y += tile + 76.0;
    }
}

fn hero_card(app: &mut App, ui: &Ui, painter: &egui::Painter, r: Rect, t: Option<&Track>) {
    let seed = t.map(|t| art::hash(&t.id)).unwrap_or(7);
    let pal = t.map(|t| th::palette_for(&t.id)).unwrap_or(th::PALETTES[0]);
    painter.rect_filled(r, CornerRadius::same(2), pal.bg);

    let mut rng = fastrand::Rng::with_seed(seed);
    for _ in 0..34 {
        let p = pos2(r.left() + r.width() * (0.45 + 0.53 * rng.f32()), r.top() + 14.0 + (r.height() - 28.0) * rng.f32());
        let g = [".", ":", "-", "·", "_"][rng.usize(..5)];
        text(painter, p, Align2::CENTER_CENTER, g, f(11.0, Fam::Mono), pal.ink.gamma_multiply(0.7), 0.0, None);
    }
    let narrow = r.width() < 560.0;
    let art_side = (r.height() - 60.0).min(r.width() * if narrow { 0.36 } else { 0.42 });
    let art_rect = Rect::from_center_size(pos2(r.right() - r.width() * 0.26, r.center().y), vec2(art_side * 1.15, art_side));
    let c = t.and_then(|t| app.art.get(&t.id, || t.cover_url()));
    art::paint(painter, art_rect, c.as_deref(), seed, 56, pal.ink, &Fam::Mono.family());

    let x = r.left() + 30.0;
    let text_w = r.width() * if narrow { 0.6 } else { 0.5 } - 30.0;
    // light palettes get dark text and a dark play button, so both stay readable
    let light = { let c = pal.bg; 0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32 > 160.0 };
    let (fg, btn, btn_icon) = if light { (Color32::from_rgb(24, 24, 26), Color32::from_rgb(24, 24, 26), Color32::WHITE) } else { (Color32::WHITE, Color32::WHITE, Color32::BLACK) };
    match t {
        Some(t) => {
            let playing = app.now.as_ref().is_some_and(|n| n.id == t.id);
            let kind = if playing && app.state != State::Idle { "now playing" } else if playing { "continue listening" } else { "last played" };
            let kicker = format!("{kind}  ·  {}", t.artist);
            text(painter, pos2(x, r.top() + 30.0), Align2::LEFT_TOP, &kicker.to_uppercase(), f(11.5, Fam::MonoMed), pal.ink, 2.2, Some(text_w));
            let base = if t.title.chars().count() > 22 { 50.0 } else { 66.0 };
            let size = if r.width() < 700.0 { base * 0.68 } else { base };
            let g = th::layout_wrap(painter, &t.title, f(size, Fam::Display), fg, -size * 0.045, text_w, 2, Some(size * 0.98));
            painter.galley(pos2(x - 3.0, r.bottom() - 104.0 - g.size().y), g, fg);
            let c = pos2(x + 26.0, r.bottom() - 54.0);
            let pr = Rect::from_center_size(c, vec2(52.0, 52.0));
            let resp = click(ui, pr, "hero-play");
            if resp.hovered() {
                app.preload(&[t.id.clone()], true);
            }
            painter.circle_filled(c, if resp.hovered() { 28.0 } else { 26.0 }, btn);
            let is_playing_now = playing && app.state == State::Playing && !app.is_paused();
            if is_playing_now { icon_pause(painter, c, 16.0, btn_icon) } else { icon_play(painter, c + vec2(2.0, 0.0), 18.0, btn_icon) }
            if resp.clicked() {
                if playing { app.toggle_pause() } else { app.play_at(vec![t.clone()], 0) }
            }
            let liked = app.lib.is_liked(&t.id);
            let label_s = if liked { "[ ✓ saved ]" } else { "[ + save ]" };
            let font = f(12.5, Fam::MonoMed);
            let size = th::measure(painter, label_s, font.clone(), 0.0) + vec2(28.0, 0.0);
            let br = Rect::from_min_size(pos2(c.x + 44.0, c.y - 20.0), vec2(size.x, 40.0));
            let resp = click(ui, br, "hero-save");
            painter.rect_stroke(br, CornerRadius::same(2), Stroke::new(1.0, pal.ink.gamma_multiply(if resp.hovered() { 1.0 } else { 0.7 })), StrokeKind::Inside);
            text(painter, br.center(), Align2::CENTER_CENTER, label_s, font, pal.ink, 0.0, None);
            tip(ui, &resp, if liked { "remove from liked" } else { "add to liked songs" });
            if resp.clicked() {
                app.toggle_like(t);
            }
        }
        None => {
            text(painter, pos2(x, r.top() + 30.0), Align2::LEFT_TOP, "WELCOME TO TUNEBOX", f(11.5, Fam::MonoMed), pal.ink, 2.2, None);
            let size = if r.width() < 700.0 { 44.0 } else { 66.0 };
            let g = th::layout_wrap(painter, "Press / to search", f(size, Fam::Display), fg, -size * 0.045, text_w, 2, Some(size * 0.97));
            painter.galley(pos2(x - 3.0, r.bottom() - 100.0 - g.size().y), g, fg);
            let mut cx = x;
            for (i, q) in ["lo-fi", "punjabi", "bollywood", "chill", "90s"].iter().enumerate() {
                if cx + 90.0 > r.right() - 20.0 {
                    break;
                }
                let (br, clicked) = bracket(ui, painter, pos2(cx, r.bottom() - 60.0), q, pal.ink, false, &format!("chip{i}"));
                cx = br.right() + 14.0;
                if clicked {
                    app.start_search(q);
                }
            }
        }
    }
}

/// Song list rows: number, cover, title / artist (clickable), album
/// (clickable), like, duration. Right-click for the menu.
fn track_rows(app: &mut App, ui: &mut Ui, tracks: &[Track], id: &str, kind: RowKind) {
    let w = ui.available_width();
    let row_h = 64.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, tracks.len() as f32 * row_h + 40.0), Sense::hover());
    let painter = ui.painter_at(rect);
    let x0 = rect.left() + pad();
    let inner = w - pad() * 2.0;
    // the album column only when there's room for it
    let show_album = inner >= 640.0;
    let album_x = if show_album { x0 + inner * 0.56 } else { x0 + inner - 120.0 };
    let playing_id = app.now.as_ref().map(|t| t.id.clone());
    let t_anim = app.started.elapsed().as_secs_f32();
    let clip = ui.clip_rect();

    for (i, t) in tracks.iter().enumerate() {
        let r = Rect::from_min_size(pos2(x0 - 12.0, rect.top() + i as f32 * row_h), vec2(inner + 24.0, row_h - 4.0));
        if !clip.intersects(r) {
            continue; // off screen
        }
        let resp = click(ui, r, (id, i));
        // Hover is judged by the pointer being over the row, so moving onto
        // the small buttons inside doesn't make the row flicker.
        let over = ui.rect_contains_pointer(r);
        let is_now = playing_id.as_deref() == Some(t.id.as_str());
        if over || is_now || resp.context_menu_opened() {
            painter.rect_filled(r, CornerRadius::same(4), if over || resp.context_menu_opened() { th::CARD_HI } else { th::CARD });
        }
        if over {
            app.preload(&[t.id.clone()], true);
        }
        let num_c = pos2(x0 + 10.0, r.center().y);
        if is_now && app.state == State::Playing && !app.is_paused() {
            let bars = ["▁", "▃", "▅", "▇"];
            let s: String = (0..3).map(|k| bars[((t_anim * 7.0 + k as f32 * 1.7).sin().abs() * 3.99) as usize]).collect();
            text(&painter, num_c, Align2::CENTER_CENTER, &s, f(12.0, Fam::Mono), th::accent(), 0.0, None);
        } else if over {
            icon_play(&painter, num_c, 11.0, th::TEXT);
        } else {
            text(&painter, num_c, Align2::CENTER_CENTER, &format!("{:02}", i + 1), f(12.5, Fam::Mono), if is_now { th::accent() } else { th::DIM }, 0.0, None);
        }
        let cov = Rect::from_min_size(pos2(x0 + 34.0, r.top() + 8.0), vec2(row_h - 20.0, row_h - 20.0));
        cover_tile(app, &painter, cov, t, None);
        let tx = cov.right() + 16.0;
        let tw = album_x - tx - 20.0;
        text(&painter, pos2(tx, r.center().y - 1.0), Align2::LEFT_BOTTOM, &t.title, f(15.5, Fam::Medium), if is_now { th::accent() } else { th::TEXT }, 0.0, Some(tw));

        let mut sub_clicked = false;
        if !t.artist.is_empty() {
            let ar = text(&painter, pos2(tx, r.center().y + 3.0), Align2::LEFT_TOP, &t.artist, f(13.5, Fam::Body), th::MUTED, 0.0, Some(tw));
            let aresp = click(ui, ar, (id, "artist", i));
            if aresp.hovered() {
                painter.line_segment([ar.left_bottom(), ar.right_bottom()], Stroke::new(1.0, th::MUTED));
            }
            if aresp.clicked() {
                let a = t.artist.clone();
                app.start_search(&a);
                sub_clicked = true;
            }
        }
        if let Some(al) = t.album.as_ref().filter(|_| show_album) {
            let alr = text(&painter, pos2(album_x, r.center().y), Align2::LEFT_CENTER, al, f(13.5, Fam::Body), th::MUTED, 0.0, Some(inner * 0.26));
            let aresp = click(ui, alr, (id, "album", i));
            if aresp.hovered() {
                painter.line_segment([alr.left_bottom(), alr.right_bottom()], Stroke::new(1.0, th::MUTED));
            }
            if aresp.clicked() {
                app.open_album_of(t);
                sub_clicked = true;
            }
        }
        // like toggle (always there, so hovering it doesn't flicker)
        let liked = app.lib.is_liked(&t.id);
        let lr = Rect::from_center_size(pos2(x0 + inner - 86.0, r.center().y), vec2(40.0, 30.0));
        let lresp = click(ui, lr, (id, "like", i));
        if over || liked {
            let s = if liked { "[♥]" } else { "[+]" };
            let c = if liked { th::accent() } else if lresp.hovered() { th::TEXT } else { th::MUTED };
            text(&painter, lr.center(), Align2::CENTER_CENTER, s, f(12.5, Fam::MonoMed), c, 0.0, None);
        }
        tip(ui, &lresp, if liked { "remove from liked" } else { "like" });
        if lresp.clicked() {
            app.toggle_like(t);
            sub_clicked = true;
        }
        if let Some(d) = t.duration_secs {
            text(&painter, pos2(x0 + inner, r.center().y), Align2::RIGHT_CENTER, &fmt_clock(d), f(12.5, Fam::Mono), th::MUTED, 0.0, None);
        }
        if kind != RowKind::Downloads && show_album && app.lib.local_file(&t.id).is_some() {
            text(&painter, pos2(x0 + inner - 130.0, r.center().y), Align2::CENTER_CENTER, "↓", f(12.5, Fam::MonoMed), th::accent(), 0.0, None);
        }
        if resp.clicked() && !sub_clicked {
            app.play_at(tracks.to_vec(), i);
        }
        resp.context_menu(|ui| track_menu(app, ui, t, tracks, i, kind));
    }
}

fn page_header(ui: &mut Ui, title: &str, sub: &str) -> Rect {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 92.0), Sense::hover());
    let painter = ui.painter_at(rect);
    let inner = w - pad() * 2.0;
    let size = if inner < 700.0 { 30.0 } else { 38.0 };
    // leave room on the right for the page's buttons
    let reserve = (inner * 0.4).min(260.0);
    text(&painter, pos2(rect.left() + pad(), rect.top() + if inner < 700.0 { 10.0 } else { 4.0 }), Align2::LEFT_TOP, title, f(size, Fam::Display), th::TEXT, -size * 0.037, Some((inner - reserve).max(140.0)));
    text(&painter, pos2(rect.left() + pad(), rect.top() + 58.0), Align2::LEFT_TOP, &sub.to_uppercase(), f(11.0, Fam::MonoMed), th::MUTED, 2.2, Some(inner));
    rect
}

fn note(ui: &mut Ui, s: &str) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
    text_wrap(&ui.painter_at(rect), pos2(rect.left() + pad(), rect.top() + 8.0), s, f(13.0, Fam::Mono), th::DIM, 0.0, w - pad() * 2.0, 2, None);
}

fn search_page(app: &mut App, ui: &mut Ui, s: crate::SearchView) {
    if s.query.is_empty() {
        page_header(ui, "Search", "type above, or try one of these");
        let w = ui.available_width();
        let tiles = ["lo-fi beats", "punjabi hits", "bollywood", "chill", "hip hop", "90s hindi", "indie", "workout"];
        let (cols, tw) = grid_cols(w - pad() * 2.0, 170.0, 16.0, 4);
        let (rect, _) = ui.allocate_exact_size(vec2(w, tiles.len().div_ceil(cols) as f32 * 126.0 + 20.0), Sense::hover());
        let painter = ui.painter_at(rect);
        for (i, q) in tiles.iter().enumerate() {
            let r = Rect::from_min_size(pos2(rect.left() + pad() + (i % cols) as f32 * (tw + 16.0), rect.top() + (i / cols) as f32 * 126.0), vec2(tw, 110.0));
            let resp = click(ui, r, ("genre", i));
            let pal = th::PALETTES[i % th::PALETTES.len()];
            painter.rect_filled(r, CornerRadius::same(2), pal.bg);
            let art_r = Rect::from_min_max(pos2(r.center().x, r.top() + 10.0), r.max - vec2(10.0, 10.0));
            art::paint(&painter, art_r, None, art::hash(q), 26, pal.ink.gamma_multiply(if resp.hovered() { 1.0 } else { 0.75 }), &Fam::Mono.family());
            let dark = pal.bg == th::PALETTES[1].bg;
            text(&painter, r.min + vec2(16.0, 14.0), Align2::LEFT_TOP, q, f(20.0, Fam::Display), if dark { Color32::from_rgb(30, 30, 30) } else { Color32::WHITE }, -0.5, Some(tw * 0.6));
            if resp.clicked() {
                app.start_search(q);
            }
        }
        return;
    }

    let sub = if s.loading { "searching…".to_string() } else { format!("{} songs · {} albums", s.songs.len(), s.albums.len()) };
    let hr = page_header(ui, &format!("“{}”", s.query), &sub);
    let painter = ui.painter().clone();
    let mut x = hr.right() - pad();
    for (tab, name) in [(SearchTab::Albums, "albums"), (SearchTab::Songs, "songs")] {
        let active = s.tab == tab;
        let (r, clicked) = bracket_right(ui, &painter, pos2(x, hr.top() + 26.0), name, if active { th::TEXT } else { th::MUTED }, active, &format!("tab-{name}"));
        x = r.left() - 10.0;
        if clicked {
            if let View::Search(v) = &mut app.view {
                v.tab = tab;
            }
        }
    }

    match s.tab {
        SearchTab::Songs => {
            if s.songs.is_empty() && !s.loading {
                note(ui, "no songs found.");
            }
            track_rows(app, ui, &s.songs, "res", RowKind::Normal);
        }
        SearchTab::Albums => {
            if s.albums.is_empty() {
                note(ui, if s.albums_loading { "looking for albums…" } else { "no albums found." });
            }
            album_grid(app, ui, &s.albums);
        }
    }
}

fn album_grid(app: &mut App, ui: &mut Ui, albums: &[Album]) {
    let w = ui.available_width();
    let inner = w - pad() * 2.0;
    let (cols, tile) = grid_cols(inner, 150.0, 18.0, 6);
    let rows = albums.len().div_ceil(cols);
    let (rect, _) = ui.allocate_exact_size(vec2(w, rows as f32 * (tile + 76.0) + 20.0), Sense::hover());
    let painter = ui.painter_at(rect);
    for (i, a) in albums.iter().enumerate() {
        let r = Rect::from_min_size(pos2(rect.left() + pad() + (i % cols) as f32 * (tile + 18.0), rect.top() + (i / cols) as f32 * (tile + 76.0)), vec2(tile, tile));
        let resp = click(ui, Rect::from_min_size(r.min, vec2(tile, tile + 56.0)), ("alb", i));
        let r = r.translate(vec2(0.0, if resp.hovered() { -3.0 } else { 0.0 }));
        album_tile(app, &painter, r, a, Some(&a.kind));
        text(&painter, pos2(r.left(), r.bottom() + 12.0), Align2::LEFT_TOP, &a.title, f(15.5, Fam::Display), th::TEXT, -0.3, Some(tile));
        let sub = [a.artist.as_str(), a.year.as_str()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" · ");
        text(&painter, pos2(r.left(), r.bottom() + 33.0), Align2::LEFT_TOP, &sub, f(13.5, Fam::Body), th::MUTED, 0.0, Some(tile));
        if resp.clicked() {
            app.open_album(a.clone());
        }
    }
}

fn album_page(app: &mut App, ui: &mut Ui, a: AlbumView) {
    let w = ui.available_width();
    let side = ((w - pad() * 2.0) * 0.3).clamp(120.0, 230.0);
    // painted first, then the space is taken for however tall it came out
    let rect = Rect::from_min_size(ui.cursor().min, vec2(w, 2000.0));
    let painter = ui.painter().clone();
    let cov = Rect::from_min_size(pos2(rect.left() + pad(), rect.top() + 4.0), vec2(side, side));
    album_tile(app, &painter, cov, &a.album, None);
    let mut bottom = cov.bottom();
    let x = cov.right() + if side < 200.0 { 20.0 } else { 32.0 };
    let tw = rect.right() - pad() - x;
    let tsize = if tw < 420.0 || side < 200.0 { 32.0 } else { 52.0 };
    let kind = [a.album.kind.as_str(), a.album.year.as_str()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join("  ·  ");
    label(&painter, pos2(x, cov.top() + 20.0), Align2::LEFT_TOP, if kind.is_empty() { "album" } else { &kind }, th::MUTED);
    let title = if a.album.title.is_empty() { "Album" } else { &a.album.title };
    let tr = text_wrap(&painter, pos2(x - 2.0, cov.top() + if side < 200.0 { 38.0 } else { 46.0 }), title, f(tsize, Fam::Display), th::TEXT, -tsize * 0.038, tw, 2, Some(tsize * 1.04));
    let ar = text(&painter, pos2(x, tr.bottom() + 10.0), Align2::LEFT_TOP, &a.album.artist, f(17.0, Fam::Body), th::MUTED, 0.0, Some(tw));
    if click(ui, ar, "album-artist").clicked() && !a.album.artist.is_empty() {
        let q = a.album.artist.clone();
        app.start_search(&q);
    }
    let total: u64 = a.tracks.iter().filter_map(|t| t.duration_secs).sum();
    if !a.tracks.is_empty() {
        let lr = label(&painter, pos2(x, ar.bottom() + 10.0), Align2::LEFT_TOP, &format!("{} songs  ·  {}", a.tracks.len(), fmt_clock(total)), th::DIM);
        let c = pos2(x + 26.0, (cov.bottom() - 26.0).max(lr.bottom() + 40.0));
        bottom = bottom.max(c.y + 28.0);
        let resp = click(ui, Rect::from_center_size(c, vec2(52.0, 52.0)), "album-play");
        painter.circle_filled(c, if resp.hovered() { 28.0 } else { 26.0 }, th::accent());
        icon_play(&painter, c + vec2(2.0, 0.0), 18.0, Color32::WHITE);
        if resp.clicked() {
            app.shuffle = false;
            app.play_at(a.tracks.clone(), 0);
        }
        let (_, sh) = bracket(ui, &painter, pos2(c.x + 46.0, c.y - 16.0), "shuffle", th::TEXT, true, "album-shuffle");
        if sh {
            app.shuffle = true;
            let i = fastrand::usize(..a.tracks.len());
            app.play_at(a.tracks.clone(), i);
        }
    }
    ui.allocate_rect(Rect::from_min_max(rect.min, pos2(rect.right(), bottom + 46.0)), Sense::hover());
    if a.loading {
        note(ui, "loading songs…");
    } else if let Some(e) = &a.error {
        note(ui, &format!("couldn't load this album: {e}"));
    }
    track_rows(app, ui, &a.tracks, "album-rows", RowKind::Normal);
}

fn liked_page(app: &mut App, ui: &mut Ui) {
    let n = app.lib.liked.len();
    let hr = page_header(ui, "Liked songs", &format!("{n} songs"));
    if n == 0 {
        note(ui, "press [+] on any song (or right-click → like) to keep it here.");
        return;
    }
    let painter = ui.painter().clone();
    let (_, play) = bracket_right(ui, &painter, pos2(hr.right() - pad(), hr.top() + 26.0), "play all", th::TEXT, true, "liked-play");
    if play {
        let l = app.lib.liked.clone();
        app.play_at(l, 0);
    }
    let liked = app.lib.liked.clone();
    track_rows(app, ui, &liked, "liked", RowKind::Normal);
}

fn downloads_page(app: &mut App, ui: &mut Ui) {
    let n = app.lib.downloads.len();
    let dir = app.settings.download_dir();
    let hr = page_header(ui, "Downloads", &format!("{n} songs · play offline"));
    let painter = ui.painter().clone();
    let (r, open) = bracket_right(ui, &painter, pos2(hr.right() - pad(), hr.top() + 26.0), "open folder", th::TEXT, true, "dl-open");
    if open {
        crate::settings::open_folder(&dir);
    }
    if n == 0 {
        note(ui, "songs you download ([ v save ] in the player, or right-click → download) show up here and play without internet.");
        return;
    }
    let (_, play) = bracket_right(ui, &painter, pos2(r.left() - 10.0, hr.top() + 26.0), "play all", th::TEXT, true, "dl-play");
    if play {
        let l: Vec<Track> = app.lib.downloads.iter().map(|d| d.track.clone()).collect();
        app.play_at(l, 0);
    }
    let list: Vec<Track> = app.lib.downloads.iter().map(|d| d.track.clone()).collect();
    track_rows(app, ui, &list, "dl", RowKind::Downloads);
}

fn history_page(app: &mut App, ui: &mut Ui) {
    let n = app.lib.history.len();
    let hr = page_header(ui, "Recently played", &format!("{n} songs"));
    if n > 0 {
        let painter = ui.painter().clone();
        let (_, clear) = bracket_right(ui, &painter, pos2(hr.right() - pad(), hr.top() + 26.0), "clear", th::MUTED, true, "hist-clear");
        if clear {
            app.lib.history.clear();
            app.lib.save();
        }
    }
    let h = app.lib.history.clone();
    track_rows(app, ui, &h, "hist", RowKind::Normal);
}

// ---------- settings ----------

/// Width of an outlined "[ label ]" button.
fn bracket_w(painter: &egui::Painter, s: &str) -> f32 {
    th::measure(painter, &format!("[ {s} ]"), f(12.5, Fam::MonoMed), 0.0).x + 28.0
}

/// Split options into lines no wider than `max_w`.
fn choice_lines(painter: &egui::Painter, options: &[&str], max_w: f32) -> Vec<(Vec<usize>, f32)> {
    let mut lines: Vec<(Vec<usize>, f32)> = vec![(vec![], 0.0)];
    for (i, o) in options.iter().enumerate() {
        let bw = bracket_w(painter, o);
        let (line, w) = lines.last().unwrap();
        if !line.is_empty() && w + 8.0 + bw > max_w {
            lines.push((vec![], 0.0));
        }
        let (line, w) = lines.last_mut().unwrap();
        if !line.is_empty() {
            *w += 8.0;
        }
        *w += bw;
        line.push(i);
    }
    lines
}

/// Rows of "[ option ]" choices, right-aligned, wrapping onto more lines
/// when they don't fit in `max_w`. Returns the clicked index.
fn choice(ui: &Ui, painter: &egui::Painter, right_center: Pos2, options: &[&str], selected: usize, id: &str, max_w: f32) -> Option<usize> {
    let mut out = None;
    for (li, (line, _)) in choice_lines(painter, options, max_w).iter().enumerate() {
        let y = right_center.y + li as f32 * 40.0;
        let mut x = right_center.x;
        for &i in line.iter().rev() {
            let active = i == selected;
            let (r, clicked) = bracket_right(ui, painter, pos2(x, y), options[i], if active { th::accent() } else { th::MUTED }, active, &format!("{id}-{i}"));
            x = r.left() - 8.0;
            if clicked {
                out = Some(i);
            }
        }
    }
    out
}

/// Lays out settings rows: name + description on the left, the control on
/// the right — or underneath, when the window is too narrow for both.
struct Form {
    painter: egui::Painter,
    x0: f32,
    right: f32,
    y: f32,
}

impl Form {
    fn avail(&self) -> f32 {
        self.right - self.x0
    }

    fn section(&mut self, name: &str) {
        self.y += 18.0;
        label(&self.painter, pos2(self.x0, self.y), Align2::LEFT_TOP, name, th::accent());
        self.y += 22.0;
        self.painter.line_segment([pos2(self.x0, self.y), pos2(self.right, self.y)], Stroke::new(1.0, th::LINE));
        self.y += 8.0;
    }

    /// A row whose control is `ctrl_w` wide and `ctrl_h` tall. Returns the
    /// point the control's right edge / first line should be centred on.
    fn row(&mut self, name: &str, desc: &str, ctrl_w: f32, ctrl_h: f32) -> Pos2 {
        let avail = self.avail();
        if ctrl_w <= avail * 0.55 && ctrl_h <= 44.0 {
            let cy = self.y + 30.0;
            let tw = avail - ctrl_w - 28.0;
            text(&self.painter, pos2(self.x0, cy - 2.0), Align2::LEFT_BOTTOM, name, f(15.0, Fam::Medium), th::TEXT, 0.0, Some(tw));
            text(&self.painter, pos2(self.x0, cy + 2.0), Align2::LEFT_TOP, desc, f(12.5, Fam::Body), th::MUTED, 0.0, Some(tw));
            self.y += 64.0;
            pos2(self.right, cy)
        } else {
            let top = self.y + 30.0;
            text(&self.painter, pos2(self.x0, top - 2.0), Align2::LEFT_BOTTOM, name, f(15.0, Fam::Medium), th::TEXT, 0.0, Some(avail));
            let d = text_wrap(&self.painter, pos2(self.x0, top + 2.0), desc, f(12.5, Fam::Body), th::MUTED, 0.0, avail, 3, None);
            let cy = d.bottom() + 12.0 + 20.0;
            self.y = cy - 20.0 + ctrl_h.max(40.0) + 12.0;
            pos2(self.right, cy)
        }
    }

    /// A row of choices; returns the clicked one.
    fn choose(&mut self, ui: &Ui, name: &str, desc: &str, options: &[&str], selected: usize, id: &str) -> Option<usize> {
        let one_line = choice_lines(&self.painter, options, f32::INFINITY)[0].1;
        let side = one_line <= self.avail() * 0.55;
        let max_w = if side { one_line } else { self.avail() };
        let lines = choice_lines(&self.painter, options, max_w).len();
        let p = self.row(name, desc, if side { one_line } else { f32::INFINITY }, lines as f32 * 40.0);
        choice(ui, &self.painter, p, options, selected, id, max_w)
    }

    fn on_off(&mut self, ui: &Ui, name: &str, desc: &str, value: &mut bool, id: &str) -> bool {
        match self.choose(ui, name, desc, &["on", "off"], (!*value) as usize, id) {
            Some(i) => {
                *value = i == 0;
                true
            }
            None => false,
        }
    }
}

fn settings_page(app: &mut App, ui: &mut Ui) {
    page_header(ui, "Settings", "changes save automatically");
    let w = ui.available_width();
    let top = ui.cursor().top();
    let mut form = Form { painter: ui.painter().clone(), x0: ui.cursor().left() + pad(), right: ui.cursor().left() + w - pad(), y: top };
    let painter = form.painter.clone();
    let (x0, right) = (form.x0, form.right);
    let mut changed = false;

    form.section("playback");
    let steps = [5u32, 10, 15, 30];
    let sel = steps.iter().position(|s| *s == app.settings.seek_step).unwrap_or(1);
    if let Some(i) = form.choose(ui, "Arrow keys jump", "← → skip by this much (hold to scrub). ↑ ↓ change volume.", &["5s", "10s", "15s", "30s"], sel, "seek") {
        app.settings.seek_step = steps[i];
        changed = true;
    }
    let vsteps = [2u32, 5, 10];
    let sel = vsteps.iter().position(|s| *s == app.settings.volume_step).unwrap_or(1);
    if let Some(i) = form.choose(ui, "Volume step", "how much ↑ ↓ change the volume", &["2%", "5%", "10%"], sel, "vstep") {
        app.settings.volume_step = vsteps[i];
        changed = true;
    }
    let fades = [0u32, 2, 4, 6, 8, 12];
    let sel = fades.iter().position(|s| *s == app.settings.crossfade_secs).unwrap_or(0);
    if let Some(i) = form.choose(ui, "Crossfade", "blend the end of a song into the start of the next", &["off", "2s", "4s", "6s", "8s", "12s"], sel, "xfade") {
        app.settings.crossfade_secs = fades[i];
        changed = true;
    }
    changed |= form.on_off(ui, "Even out volume", "play every song at about the same loudness", &mut app.settings.normalize, "norm");
    changed |= form.on_off(ui, "Skip silence", "jump over long quiet gaps inside songs", &mut app.settings.skip_silence, "silence");
    let eq: Vec<&str> = crate::fx::EQ_PRESETS.iter().map(|(n, _)| *n).collect();
    if let Some(i) = form.choose(ui, "Equaliser", "shape the sound", &eq, app.settings.eq_preset, "eq") {
        app.settings.eq_preset = i;
        changed = true;
    }
    let sel = (app.settings.quality == crate::settings::Quality::DataSaver) as usize;
    if let Some(i) = form.choose(ui, "Audio quality", "data saver loads faster on slow connections", &["high", "data saver"], sel, "quality") {
        app.settings.quality = if i == 0 { crate::settings::Quality::High } else { crate::settings::Quality::DataSaver };
        app.quality_changed();
    }
    changed |= form.on_off(ui, "Instant play", "get songs you're likely to play ready in the background so they start right away", &mut app.settings.preload, "preload");
    changed |= form.on_off(ui, "Keep playing similar songs", "when the queue ends, continue with songs like the last one", &mut app.settings.autoplay_radio, "radio");
    if form.on_off(ui, "Remember shuffle", "keep shuffle on or off between restarts", &mut app.settings.keep_shuffle, "keepshuf") {
        app.lib.shuffle = app.shuffle;
        app.lib.save();
        changed = true;
    }

    form.section("lyrics");
    let mut srcs = vec!["best"];
    srcs.extend(crate::lyrics::SOURCES.iter().map(|s| *s));
    if let Some(i) = form.choose(ui, "Lyrics from", "“best” asks every source and keeps word-by-word or synced lyrics first", &srcs, app.settings.lyrics_source_idx, "lsrc") {
        app.settings.lyrics_source_idx = i;
        app.lyrics.clear();
        if app.np_tab == crate::NpTab::Lyrics {
            app.ensure_lyrics();
        }
        changed = true;
    }
    let sizes = [85u32, 100, 115, 130];
    let sel = sizes.iter().position(|s| *s == app.settings.lyrics_size).unwrap_or(1);
    if let Some(i) = form.choose(ui, "Lyrics size", "text size of the lyrics", &["85%", "100%", "115%", "130%"], sel, "lsize") {
        app.settings.lyrics_size = sizes[i];
        changed = true;
    }

    form.section("look");
    let accents = crate::theme::ACCENTS;
    let p = form.row("Accent colour", "used for the playing song, progress bar, highlights", accents.len() as f32 * 38.0, 30.0);
    {
        let mut x = p.x - 12.0;
        for (i, (name, c)) in accents.iter().enumerate().rev() {
            let center = pos2(x, p.y);
            let resp = click(ui, Rect::from_center_size(center, vec2(26.0, 26.0)), ("accent", i));
            painter.circle_filled(center, 11.0, *c);
            if app.settings.accent == i {
                painter.circle_stroke(center, 15.0, Stroke::new(1.5, th::TEXT));
            }
            tip(ui, &resp, name);
            if resp.clicked() {
                app.settings.accent = i;
                changed = true;
            }
            x -= 38.0;
        }
    }
    changed |= form.on_off(ui, "Colour covers", "draw ASCII covers in the picture's own colours", &mut app.settings.full_colour, "fullcol");

    // ASCII styles as clickable previews (of the playing song's cover, if any)
    {
        let names = art::style_names();
        let tile = 76.0;
        let gap = 12.0;
        let per_line = (((form.avail() + gap) / (tile + gap)).floor() as usize).max(1);
        let lines = names.len().div_ceil(per_line);
        let p = form.row("ASCII style", "the characters covers and art are drawn with — click one", f32::INFINITY, lines as f32 * (tile + 36.0) + 6.0);
        let top = p.y - 20.0;
        let (cid, seed, url) = match &app.now {
            Some(t) => (t.id.clone(), art::hash(&t.id), t.cover_url()),
            None => (String::new(), 11, String::new()),
        };
        let cover = (!cid.is_empty()).then(|| app.art.get(&cid, || url)).flatten();
        let pal = if cid.is_empty() { th::PALETTES[4 % th::PALETTES.len()] } else { th::palette_for(&cid) };
        for (k, name) in names.iter().enumerate() {
            let r = Rect::from_min_size(pos2(x0 + (k % per_line) as f32 * (tile + gap), top + (k / per_line) as f32 * (tile + 36.0)), vec2(tile, tile));
            let resp = click(ui, Rect::from_min_max(r.min, r.max + vec2(0.0, 22.0)), ("style", k));
            let bg = match &cover {
                Some(c) if app.settings.full_colour => c.tile_colour(),
                _ => pal.bg,
            };
            painter.rect_filled(r, CornerRadius::same(2), bg);
            art::set_style(k);
            art::paint(&painter, r.shrink(5.0), cover.as_deref(), seed, 18, pal.ink, &Fam::Mono.family());
            let active = app.settings.charset == k;
            if active || resp.hovered() {
                painter.rect_stroke(r.expand(3.0), CornerRadius::same(3), Stroke::new(1.5, if active { th::accent() } else { th::MUTED }), StrokeKind::Outside);
            }
            text(&painter, pos2(r.center().x, r.bottom() + 8.0), Align2::CENTER_TOP, name, f(11.5, Fam::Mono), if active { th::accent() } else { th::MUTED }, 0.0, Some(tile + gap));
            if resp.clicked() {
                app.settings.charset = k;
                changed = true;
            }
        }
        art::set_style(app.settings.charset);
    }
    let scales = [0.85f32, 1.0, 1.15, 1.3];
    let sel = scales.iter().position(|s| (s - app.settings.ui_scale).abs() < 0.01).unwrap_or(1);
    if let Some(i) = form.choose(ui, "Interface size", "make everything bigger or smaller", &["85%", "100%", "115%", "130%"], sel, "scale") {
        app.settings.ui_scale = scales[i];
        changed = true;
    }
    changed |= form.on_off(ui, "Visualizer", "the ## bars on the now playing screen", &mut app.settings.visualizer, "viz");
    if let Some(i) = form.choose(ui, "Back button in the player", "where “← home” sits on the now playing screen", &["top-left corner", "player side"], (!app.settings.np_back_left) as usize, "npback") {
        app.settings.np_back_left = i == 0;
        changed = true;
    }
    changed |= form.on_off(ui, "Start in full screen", "open tunebox full screen (F11 toggles any time)", &mut app.settings.start_fullscreen, "startfs");

    form.section("search");
    let sel = (app.settings.search_source == crate::settings::SearchSource::YouTube) as usize;
    if let Some(i) = form.choose(ui, "Search with", "YouTube Music finds songs with album info; YouTube finds everything", &["youtube music", "youtube"], sel, "source") {
        app.settings.search_source = if i == 0 { crate::settings::SearchSource::YouTubeMusic } else { crate::settings::SearchSource::YouTube };
        changed = true;
    }
    changed |= form.on_off(ui, "Suggestions while typing", "songs, artists and albums under the search box", &mut app.settings.suggestions, "sugg");

    form.section("downloads");
    let p = form.row("Download folder", "where [ v save ] puts songs", 520.0, 34.0);
    {
        let cy = p.y;
        let (r_reset, reset) = bracket_right(ui, &painter, pos2(right, cy), "reset", th::MUTED, true, "dl-reset");
        let (r_open, open) = bracket_right(ui, &painter, pos2(r_reset.left() - 8.0, cy), "open", th::MUTED, true, "dl-open2");
        let field_left = if p.x - 520.0 >= x0 + form.avail() * 0.4 { r_open.left() - 380.0 } else { x0 };
        let field = Rect::from_min_max(pos2(field_left.max(x0), cy - 17.0), pos2(r_open.left() - 12.0, cy + 17.0));
        painter.rect_filled(field, CornerRadius::same(6), th::CARD);
        let resp = ui.put(
            field.shrink2(vec2(12.0, 9.0)),
            egui::TextEdit::singleline(&mut app.settings.download_dir).frame(egui::Frame::NONE).font(f(13.0, Fam::Mono)).margin(egui::Margin::ZERO),
        );
        if resp.lost_focus() {
            changed = true;
        }
        if reset {
            app.settings.download_dir = crate::settings::default_download_dir().display().to_string();
            changed = true;
        }
        if open {
            crate::settings::open_folder(&app.settings.download_dir());
        }
    }

    form.section("library");
    let p = form.row("Import from Spotify", "bring your liked songs or playlists over", 150.0, 34.0);
    if bracket_right(ui, &painter, p, "import", th::MUTED, true, "goto-import").1 {
        app.go(View::Import);
    }
    for (key, name, desc) in [("hist", "Clear history", "forget recently played songs"), ("liked", "Clear liked songs", "remove every song from liked")] {
        let confirming = app.confirm.is_some_and(|(k, t)| k == key && t.elapsed() < Duration::from_secs(4));
        let label_s = if confirming { "click again to clear" } else { "clear" };
        let p = form.row(name, desc, bracket_w(&painter, label_s), 34.0);
        let (_, c) = bracket_right(ui, &painter, p, label_s, if confirming { th::accent() } else { th::MUTED }, true, &format!("clear-{key}"));
        if c {
            if confirming {
                if key == "hist" { app.lib.history.clear() } else { app.lib.liked.clear() }
                app.lib.save();
                app.confirm = None;
                app.set_status(format!("{} cleared", if key == "hist" { "history" } else { "liked songs" }));
            } else {
                app.confirm = Some((if key == "hist" { "hist" } else { "liked" }, Instant::now()));
            }
        }
    }

    form.section("about");
    let info = app.ytdlp_info.clone();
    let p = form.row("yt-dlp", &info, 170.0, 34.0);
    if bracket_right(ui, &painter, p, "update yt-dlp", th::MUTED, true, "ytdlp-up").1 {
        app.update_ytdlp();
    }
    {
        let (checking, avail, err) = {
            let u = crate::updater::lock(&app.update);
            (u.checking, u.available.as_ref().map(|r| r.version.clone()), u.error.clone())
        };
        let desc = match (&avail, checking, &err) {
            (_, true, _) => "checking…".to_string(),
            (Some(v), _, _) => format!("tunebox {v} is out"),
            (None, _, Some(e)) => format!("couldn't check: {e}"),
            _ => "looks on GitHub for a newer version".to_string(),
        };
        let label_s = if avail.is_some() { "download" } else { "check now" };
        let p = form.row("updates", &desc, bracket_w(&painter, label_s), 34.0);
        if bracket_right(ui, &painter, p, label_s, if avail.is_some() { th::accent() } else { th::MUTED }, true, "upd").1 {
            if avail.is_some() {
                crate::updater::install(&app.update, ui.ctx().clone());
            } else {
                crate::updater::check(&app.update, ui.ctx().clone());
            }
        }
    }
    let p = form.row(&format!("tunebox {}", env!("CARGO_PKG_VERSION")), "settings, liked songs and history live in the app data folder", 190.0, 34.0);
    if bracket_right(ui, &painter, p, "open data folder", th::MUTED, true, "data-open").1 {
        if let Some(d) = directories::ProjectDirs::from("", "", "tunebox") {
            crate::settings::open_folder(d.data_dir());
        }
    }
    let mut y = form.y + 10.0;
    label(&painter, pos2(x0, y), Align2::LEFT_TOP, "keys", th::MUTED);
    y += 26.0;
    let two_col = form.avail() > 520.0;
    for (k, d) in [
        ("/", "search"),
        ("space", "play / pause"),
        ("← →", "skip back / forward (hold to scrub)"),
        ("↑ ↓", "volume"),
        ("F11", "full screen"),
        ("esc", "close / leave the player"),
        ("right-click a song", "play next, add to queue, download, go to album…"),
        ("mouse back / forward", "go back / forward"),
        ("drop a file", "import a Spotify export"),
    ] {
        text(&painter, pos2(x0, y), Align2::LEFT_TOP, k, f(12.5, Fam::MonoMed), th::TEXT, 0.0, None);
        if two_col {
            text(&painter, pos2(x0 + 220.0, y), Align2::LEFT_TOP, d, f(12.5, Fam::Mono), th::MUTED, 0.0, Some(right - x0 - 220.0));
            y += 22.0;
        } else {
            text(&painter, pos2(x0, y + 18.0), Align2::LEFT_TOP, d, f(12.5, Fam::Mono), th::MUTED, 0.0, Some(right - x0));
            y += 44.0;
        }
    }
    // take exactly as much room as the rows used, so nothing is cut off
    ui.allocate_rect(Rect::from_min_max(pos2(x0 - pad(), top), pos2(right + pad(), y + 40.0)), Sense::hover());

    if changed {
        app.settings_changed();
    }
}

// ---------- Spotify import ----------

fn import_page(app: &mut App, ui: &mut Ui) {
    use crate::spotify::{Phase, Source};
    page_header(ui, "Import from Spotify", "bring your songs over — they're matched on YouTube Music and added to Liked songs");
    let w = ui.available_width();
    let top = ui.cursor().top();
    let x0 = ui.cursor().left() + pad();
    let right = ui.cursor().left() + w - pad();
    let inner = right - x0;
    let painter = ui.painter().clone();
    let mut y = top + 4.0;

    // progress of the current import
    if let Some(job) = app.import.clone() {
        let st = job.lock();
        let done = job.done_count.load(std::sync::atomic::Ordering::Relaxed);
        let found = job.found_count.load(std::sync::atomic::Ordering::Relaxed);
        let card = Rect::from_min_size(pos2(x0, y), vec2(inner, 132.0));
        painter.rect_filled(card, CornerRadius::same(4), th::CARD);
        let (head, sub) = match &st.phase {
            Phase::Reading => ("reading your songs…".to_string(), String::new()),
            Phase::SigningIn => ("waiting for you to allow access in the browser…".to_string(), format!("a Spotify page opened; after you agree it comes back to {}", crate::spotify::REDIRECT_URI)),
            Phase::Matching => (format!("matching “{}” on YouTube Music", st.name), format!("{done} / {} checked  ·  {found} found  ·  {} not found", st.total, st.missed.len())),
            Phase::Done => (format!("done: {found} of {} songs from “{}” are in Liked songs", st.total, st.name), if st.missed.is_empty() { String::new() } else { format!("{} couldn't be matched — listed below", st.missed.len()) }),
            Phase::Failed(e) => (format!("couldn't import: {e}"), String::new()),
        };
        text(&painter, card.min + vec2(20.0, 20.0), Align2::LEFT_TOP, &head, f(16.0, Fam::Medium), th::TEXT, 0.0, Some(inner - 140.0));
        text(&painter, card.min + vec2(20.0, 48.0), Align2::LEFT_TOP, &sub, f(12.5, Fam::Mono), th::MUTED, 0.0, Some(inner - 40.0));
        // ASCII progress
        let font = f(12.0, Fam::Mono);
        let cw = th::measure(&painter, "=", font.clone(), 0.0).x.max(1.0);
        let n = (((inner - 40.0) / cw) as usize).max(10);
        let frac = if st.total > 0 { done as f32 / st.total as f32 } else { 0.0 };
        let filled = ((frac * n as f32) as usize).min(n);
        let mut job_l = egui::text::LayoutJob::default();
        job_l.append(&"=".repeat(filled), 0.0, egui::TextFormat { font_id: font.clone(), color: th::accent(), ..Default::default() });
        job_l.append(&"-".repeat(n - filled), 0.0, egui::TextFormat { font_id: font, color: th::FAINT, ..Default::default() });
        if st.total > 0 {
            painter.galley(card.min + vec2(20.0, 84.0), painter.layout_job(job_l), th::TEXT);
        }
        let busy = matches!(st.phase, Phase::Reading | Phase::SigningIn | Phase::Matching);
        let missed = st.missed.clone();
        drop(st);
        if busy && bracket_right(ui, &painter, pos2(card.right() - 20.0, card.top() + 30.0), "stop", th::MUTED, true, "imp-stop").1 {
            job.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if !busy && bracket_right(ui, &painter, pos2(card.right() - 20.0, card.top() + 30.0), "close", th::MUTED, true, "imp-close").1 {
            app.import = None;
        }
        y = card.bottom() + 20.0;
        if !busy && !missed.is_empty() {
            label(&painter, pos2(x0, y), Align2::LEFT_TOP, "not found — search for these by hand", th::DIM);
            y += 24.0;
            for m in missed.iter().take(40) {
                let s = if m.artist.is_empty() { m.title.clone() } else { format!("{} — {}", m.title, m.artist) };
                let r = text(&painter, pos2(x0, y), Align2::LEFT_TOP, &s, f(13.0, Fam::Body), th::MUTED, 0.0, Some(inner));
                let resp = click(ui, r, ("missed", &s));
                if resp.hovered() {
                    painter.line_segment([r.left_bottom(), r.right_bottom()], Stroke::new(1.0, th::MUTED));
                }
                if resp.clicked() {
                    app.query = format!("{} {}", m.title, m.artist).trim().to_string();
                    let q = app.query.clone();
                    app.start_search(&q);
                }
                y += 22.0;
            }
            if missed.len() > 40 {
                text(&painter, pos2(x0, y), Align2::LEFT_TOP, &format!("…and {} more", missed.len() - 40), f(12.5, Fam::Mono), th::DIM, 0.0, None);
                y += 22.0;
            }
        }
        y += 16.0;
    }

    let busy = app.import.as_ref().is_some_and(|j| matches!(j.lock().phase, Phase::Reading | Phase::SigningIn | Phase::Matching));
    let field = |app_s: &mut String, ui: &mut Ui, r: Rect, hint: &str, id: &str| -> egui::Response {
        painter.rect_filled(r, CornerRadius::same(6), th::CARD);
        ui.put(
            r.shrink2(vec2(12.0, 9.0)),
            egui::TextEdit::singleline(app_s)
                .id(Id::unique(id))
                .frame(egui::Frame::NONE)
                .hint_text(egui::RichText::new(hint).color(th::DIM).font(f(13.0, Fam::Mono)))
                .font(f(13.0, Fam::Mono))
                .text_color(th::TEXT)
                .margin(egui::Margin::ZERO),
        )
    };
    // a numbered card; returns the row for its input + buttons
    let block = |y: &mut f32, n: &str, title: &str, lines: &[&str]| -> Rect {
        let top = *y;
        text(&painter, pos2(x0 + 20.0, top + 20.0), Align2::LEFT_TOP, n, f(13.0, Fam::MonoMed), th::accent(), 0.0, None);
        let tr = text_wrap(&painter, pos2(x0 + 52.0, top + 18.0), title, f(16.0, Fam::Medium), th::TEXT, 0.0, inner - 72.0, 2, None);
        let mut ly = tr.bottom() + 8.0;
        for l in lines {
            let r = text_wrap(&painter, pos2(x0 + 52.0, ly), l, f(12.5, Fam::Body), th::MUTED, 0.0, inner - 72.0, 4, None);
            ly = r.bottom() + 3.0;
        }
        let row = Rect::from_min_max(pos2(x0 + 52.0, ly + 14.0), pos2(right - 20.0, ly + 48.0));
        let r = Rect::from_min_max(pos2(x0, top), pos2(right, row.bottom() + 18.0));
        painter.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, th::LINE), StrokeKind::Inside);
        *y = r.bottom() + 16.0;
        row
    };

    // 1. link
    let row = block(&mut y, "01", "A playlist or album link", &["paste a public Spotify link (up to the first 100 songs).", "for liked songs: in Spotify, select them all (Ctrl+A) and drag them into a new playlist, then share its link."]);
    let bw = bracket_w(&painter, "import");
    let resp = field(&mut app.import_link, ui, Rect::from_min_max(row.min, pos2(row.right() - bw - 12.0, row.bottom())), "https://open.spotify.com/playlist/…", "imp-link");
    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    if (bracket_right(ui, &painter, pos2(row.right(), row.center().y), "import", th::TEXT, true, "imp-link-go").1 || enter) && !busy && !app.import_link.trim().is_empty() {
        let l = app.import_link.trim().to_string();
        app.start_import(Source::Link(l));
    }

    // 2. file
    let row = block(&mut y, "02", "A file from Spotify (or anywhere)", &["Spotify → Account → Privacy → “Download your data” gives YourLibrary.json (all liked songs) and Playlist1.json.", "Exportify CSVs and plain “Artist - Title” lists work too. Drop the file on this window, or paste its path."]);
    let resp = field(&mut app.import_path, ui, Rect::from_min_max(row.min, pos2(row.right() - bw - 12.0, row.bottom())), "C:\\Users\\you\\Downloads\\YourLibrary.json", "imp-path");
    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    if (bracket_right(ui, &painter, pos2(row.right(), row.center().y), "import", th::TEXT, true, "imp-file-go").1 || enter) && !busy && !app.import_path.trim().is_empty() {
        let p = std::path::PathBuf::from(app.import_path.trim().trim_matches('"'));
        app.start_import(Source::File(p));
    }

    // 3. account
    let row = block(&mut y, "03", "Sign in with your own Spotify app (all liked songs)", &[
        "1. at developer.spotify.com/dashboard create an app (free) — any name, “Web API” ticked.",
        &format!("2. add the redirect URI  {}  and save.", crate::spotify::REDIRECT_URI),
        "3. paste its Client ID here and connect. tunebox only asks to read your library.",
    ]);
    let cw = bracket_w(&painter, "connect");
    let dw = bracket_w(&painter, "dashboard");
    field(&mut app.settings.spotify_client_id, ui, Rect::from_min_max(row.min, pos2(row.right() - cw - dw - 20.0, row.bottom())), "Client ID", "imp-cid");
    let (dr, dash) = bracket_right(ui, &painter, pos2(row.right(), row.center().y), "dashboard", th::MUTED, true, "imp-dash");
    if dash {
        crate::settings::open_url("https://developer.spotify.com/dashboard");
    }
    if bracket_right(ui, &painter, pos2(dr.left() - 8.0, row.center().y), "connect", th::TEXT, true, "imp-connect").1 && !busy {
        app.settings.save();
        let client_id = app.settings.spotify_client_id.trim().to_string();
        app.start_import(Source::Account { client_id });
    }

    ui.allocate_rect(Rect::from_min_max(pos2(x0 - pad(), top), pos2(right + pad(), y + 30.0)), Sense::hover());
}

// ---------- ASCII progress bar ----------

fn ascii_progress(app: &mut App, ui: &Ui, painter: &egui::Painter, r: Rect, size: f32, head: bool, id: &str) {
    let font = f(size, Fam::Mono);
    let cw = th::measure(painter, "=", font.clone(), 0.0).x.max(1.0);
    let n = ((r.width() / cw) as usize).max(10);
    let total = app.duration.map(|d| d.as_secs_f32()).unwrap_or(0.0).max(1.0);
    let pos = app.seek_drag.unwrap_or(app.position().as_secs_f32()).clamp(0.0, total);
    let frac = if app.state == State::Playing { pos / total } else { 0.0 };
    let played = ((frac * n as f32) as usize).min(n);
    let buffered = ((app.buffered() * n as f32) as usize).clamp(played, n);

    let mut job = egui::text::LayoutJob::default();
    let fmt = |c: Color32| egui::TextFormat { font_id: font.clone(), color: c, ..Default::default() };
    let _ = head;
    let accent = song_accent(app);
    job.append(&"=".repeat(played), 0.0, fmt(accent));
    if head {
        job.append("o", 0.0, fmt(th::TEXT));
        let rest = n.saturating_sub(played + 1);
        let s: String = (0..rest).map(|i| if i % 2 == 0 { '-' } else { ' ' }).collect();
        job.append(&s, 0.0, fmt(th::FAINT));
    } else {
        job.append(&"-".repeat(buffered - played), 0.0, fmt(th::DIM));
        job.append(&"-".repeat(n - buffered), 0.0, fmt(th::FAINT));
    }
    let g = painter.layout_job(job);
    painter.galley(pos2(r.left(), r.center().y - g.size().y / 2.0), g, th::TEXT);

    let resp = drag(ui, r.expand2(vec2(0.0, 6.0)), id);
    if (resp.dragged() || resp.is_pointer_button_down_on()) && app.state == State::Playing {
        if let Some(p) = resp.interact_pointer_pos() {
            let fr = ((p.x - r.left()) / r.width()).clamp(0.0, 1.0);
            app.seek_drag = Some(fr * total);
        }
    } else if let Some(p) = resp.hover_pos().filter(|_| app.state == State::Playing) {
        let t = ((p.x - r.left()) / r.width()).clamp(0.0, 1.0) * total;
        tip(ui, &resp, &fmt_clock(t as u64));
    }
    if resp.drag_stopped() || resp.clicked() {
        if let Some(t) = app.seek_drag.take() {
            app.seek(Duration::from_secs_f32(t));
        }
    }
}

// ---------- bottom player bar ----------

fn player_bar(app: &mut App, ui: &mut Ui) {
    let rect = ui.max_rect();
    let painter = ui.painter().clone();
    painter.line_segment([rect.left_top(), rect.right_top()], Stroke::new(1.0, th::LINE));
    let cy = rect.center().y;
    let cx = rect.center().x;
    let narrow = rect.width() < 700.0;
    let play_d: f32 = if narrow { 36.0 } else { 40.0 };
    // the middle column (controls + progress) and what's left either side
    let bw = (rect.width() * 0.32).clamp(150.0, 520.0);
    let mid_half = (2.0 * play_d * 1.05 + play_d * 0.5).max(bw / 2.0 + 52.0);
    let left_room = cx - mid_half - 20.0 - (rect.left() + 24.0);
    let right_room = rect.right() - 24.0 - (cx + mid_half + 20.0);

    if let Some(t) = app.now.clone() {
        let side = if narrow { 48.0 } else { 56.0 };
        let cov = Rect::from_min_size(pos2(rect.left() + if narrow { 16.0 } else { 24.0 }, cy - side / 2.0), vec2(side, side));
        // title only when there's room next to the controls
        let tw = (left_room - side - 14.0 - 44.0).min(250.0);
        let show_text = tw >= 60.0;
        let resp = click(ui, Rect::from_min_size(cov.min, vec2(side + if show_text { 14.0 + tw } else { 0.0 }, side)), "bar-np");
        cover_tile(app, &painter, cov, &t, None);
        let mut like_x = cov.right() + 18.0;
        if show_text {
            let tr = text(&painter, pos2(cov.right() + 14.0, cy - 2.0), Align2::LEFT_BOTTOM, &t.title, f(15.0, Fam::Display), th::TEXT, -0.2, Some(tw));
            let sub = if app.state == State::Loading || app.resuming.is_some() { "loading…".to_string() } else { t.artist.clone() };
            let sr = text(&painter, pos2(cov.right() + 14.0, cy + 3.0), Align2::LEFT_TOP, &sub, f(13.0, Fam::Body), th::MUTED, 0.0, Some(tw));
            like_x = tr.right().max(sr.right()) + 22.0;
        }
        tip(ui, &resp, &format!("{} — {}", t.title, t.artist));
        // like, right after the title (when it fits)
        let liked = app.lib.is_liked(&t.id);
        let lr = Rect::from_center_size(pos2(like_x, cy), vec2(30.0, 30.0));
        let mut like_clicked = false;
        if lr.right() < cx - mid_half - 4.0 {
            let lresp = click(ui, lr, "bar-like");
            let lc = if liked { song_accent(app) } else if lresp.hovered() { th::TEXT } else { th::MUTED };
            text(&painter, lr.center(), Align2::CENTER_CENTER, if liked { "♥" } else { "♡" }, f(18.0, Fam::Body), lc, 0.0, None);
            tip(ui, &lresp, if liked { "remove from liked" } else { "like" });
            if lresp.clicked() {
                app.toggle_like(&t);
                like_clicked = true;
            }
        }
        if resp.clicked() && !like_clicked && !lr.contains(resp.interact_pointer_pos().unwrap_or(Pos2::ZERO)) {
            app.now_view = true;
        }
        let q = app.queue.clone();
        let qp = app.queue_pos;
        resp.context_menu(|ui| track_menu(app, ui, &t, &q, qp, RowKind::Normal));
    } else if left_room > 120.0 {
        text(&painter, pos2(rect.left() + 24.0, cy), Align2::LEFT_CENTER, "nothing playing", f(13.0, Fam::Mono), th::DIM, 0.0, None);
    }

    controls(app, ui, &painter, cx, cy - 12.0, play_d, Color32::WHITE, Color32::BLACK, 0.0, "bar");
    // a thin line in the song's colour along the top edge
    if app.now.is_some() {
        let frac = app.duration.map(|d| (app.position().as_secs_f32() / d.as_secs_f32().max(1.0)).clamp(0.0, 1.0)).unwrap_or(0.0);
        painter.line_segment([rect.left_top(), pos2(rect.left() + rect.width() * frac, rect.top())], Stroke::new(2.0, song_accent(app)));
    }

    let pr = Rect::from_center_size(pos2(cx, cy + 25.0), vec2(bw, 14.0));
    let pos = app.position().as_secs();
    text(&painter, pos2(pr.left() - 12.0, pr.center().y), Align2::RIGHT_CENTER, &fmt_clock(app.seek_drag.map(|s| s as u64).unwrap_or(pos)), f(11.5, Fam::Mono), th::MUTED, 0.0, None);
    let dur = app.duration.map(|d| fmt_clock(d.as_secs())).unwrap_or_else(|| "-:--".into());
    text(&painter, pos2(pr.right() + 12.0, pr.center().y), Align2::LEFT_CENTER, &dur, f(11.5, Fam::Mono), th::MUTED, 0.0, None);
    ascii_progress(app, ui, &painter, pr, 11.5, false, "bar-prog");

    // right side: [ now playing ] and the volume, as space allows
    let np_w = bracket_w(&painter, "now playing");
    let mut vol_right = rect.right() - 24.0;
    if right_room >= np_w + 200.0 {
        let (npr, np_click) = bracket_right(ui, &painter, pos2(rect.right() - 24.0, cy), "now playing", th::TEXT, true, "np-btn");
        if np_click && app.now.is_some() {
            app.now_view = true;
        }
        vol_right = npr.left() - 28.0;
    }
    if vol_right - (cx + mid_half + 20.0) >= 160.0 {
        volume(app, ui, &painter, pos2(vol_right, cy), "vol");
    } else if right_room >= 40.0 {
        // just a way into the full player
        let r = Rect::from_center_size(pos2(rect.right() - 34.0, cy), vec2(36.0, 36.0));
        let resp = click(ui, r, "np-mini");
        text(&painter, r.center(), Align2::CENTER_CENTER, "⤢", f(18.0, Fam::Body), if resp.hovered() { th::TEXT } else { th::MUTED }, 0.0, None);
        tip(ui, &resp, "now playing");
        if resp.clicked() && app.now.is_some() {
            app.now_view = true;
        }
    }
}

fn volume(app: &mut App, ui: &Ui, painter: &egui::Painter, right_center: Pos2, id: &str) {
    let n = 14;
    let font = f(13.0, Fam::MonoMed);
    let cw = th::measure(painter, "|", font.clone(), 0.0).x;
    let w = cw * n as f32;
    let r = Rect::from_min_size(pos2(right_center.x - w, right_center.y - 10.0), vec2(w, 20.0));
    let filled = ((app.lib.volume * n as f32).round() as usize).min(n);
    let mut job = egui::text::LayoutJob::default();
    job.append(&"|".repeat(filled), 0.0, egui::TextFormat { font_id: font.clone(), color: th::TEXT, ..Default::default() });
    job.append(&"|".repeat(n - filled), 0.0, egui::TextFormat { font_id: font.clone(), color: th::FAINT, ..Default::default() });
    let g = painter.layout_job(job);
    painter.galley(pos2(r.left(), r.center().y - g.size().y / 2.0), g, th::TEXT);
    let vr = text(painter, pos2(r.left() - 10.0, r.center().y), Align2::RIGHT_CENTER, if app.lib.volume <= 0.001 { "mute" } else { "vol" }, f(12.0, Fam::Mono), th::MUTED, 0.0, None);
    let mresp = click(ui, vr.expand(4.0), (id, "mute"));
    tip(ui, &mresp, "mute / unmute");
    if mresp.clicked() {
        let key = Id::unique("unmute-vol");
        if app.lib.volume > 0.001 {
            ui.ctx().data_mut(|d| d.insert_temp(key, app.lib.volume));
            app.lib.volume = 0.0;
        } else {
            app.lib.volume = ui.ctx().data_mut(|d| d.get_temp::<f32>(key)).unwrap_or(0.6);
        }
        app.apply_volume();
        app.lib.save();
    }
    let resp = drag(ui, r.expand(4.0), id);
    if resp.dragged() || resp.clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            app.lib.volume = ((p.x - r.left()) / r.width()).clamp(0.0, 1.0);
            app.apply_volume();
        }
    }
    if resp.drag_stopped() || resp.clicked() {
        app.lib.save();
    }
    let scroll = if resp.hovered() { ui.input(|i| i.smooth_scroll_delta.y) } else { 0.0 };
    if scroll != 0.0 {
        app.change_volume(scroll * 0.002);
    }
    tip(ui, &resp, &format!("{:.0}%", app.lib.volume * 100.0));
}

/// shuffle · prev · play/pause · next · repeat, centred on `cx`.
fn controls(app: &mut App, ui: &Ui, painter: &egui::Painter, cx: f32, cy: f32, play_d: f32, play_bg: Color32, play_fg: Color32, gap: f32, id: &str) {
    let step = play_d * 1.05 + gap;
    let paused = app.is_paused() || app.state != State::Playing;
    let items: [(f32, &str); 5] = [(-2.0, "shuffle"), (-1.0, "prev"), (0.0, "play"), (1.0, "next"), (2.0, "repeat")];
    for (k, what) in items {
        let c = pos2(cx + k * step, cy);
        let d = if what == "play" { play_d } else { play_d * 0.8 };
        let resp = click(ui, Rect::from_center_size(c, vec2(d, d)), (id, what));
        if what == "play" && app.state == State::Loading && resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Progress);
        }
        let hover = resp.hovered();
        let on_c = song_accent(app);
        let ic = |on: bool| if on { on_c } else if hover { th::TEXT } else { th::MUTED.gamma_multiply(1.2) };
        let s = play_d * 0.36;
        match what {
            "shuffle" => icon_shuffle(painter, c, s * 1.1, ic(app.shuffle)),
            "prev" => icon_skip(painter, c, s, if hover { th::TEXT } else { th::MUTED.gamma_multiply(1.3) }, false),
            "next" => icon_skip(painter, c, s, if hover { th::TEXT } else { th::MUTED.gamma_multiply(1.3) }, true),
            "repeat" => icon_repeat(painter, c, s * 1.15, ic(app.repeat != Repeat::Off), app.repeat == Repeat::One),
            _ => {
                painter.circle_filled(c, play_d / 2.0 + if hover { 1.5 } else { 0.0 }, play_bg);
                if app.state == State::Loading || app.resuming.is_some() {
                    let t = app.started.elapsed().as_secs_f32();
                    let spin = ["|", "/", "-", "\\"][(t * 10.0) as usize % 4];
                    text(painter, c, Align2::CENTER_CENTER, spin, f(play_d * 0.42, Fam::MonoMed), play_fg, 0.0, None);
                } else if paused {
                    icon_play(painter, c + vec2(play_d * 0.04, 0.0), play_d * 0.36, play_fg);
                } else {
                    icon_pause(painter, c, play_d * 0.34, play_fg);
                }
            }
        }
        let tipt = match what {
            "shuffle" => if app.shuffle { "shuffle: on" } else { "shuffle: off" },
            "prev" => "previous",
            "next" => "next",
            "repeat" => match app.repeat {
                Repeat::Off => "repeat: off",
                Repeat::All => "repeat: all",
                Repeat::One => "repeat: one",
            },
            _ => "play / pause (space)",
        };
        tip(ui, &resp, tipt);
        if resp.clicked() {
            match what {
                "shuffle" => app.toggle_shuffle(),
                "prev" => app.prev(),
                "next" => app.next(),
                "repeat" => app.cycle_repeat(),
                _ => app.toggle_pause(),
            }
        }
    }
}

// ---------- now playing ----------

fn back_home(app: &mut App, ui: &Ui, painter: &egui::Painter, pos: Pos2, id: &str) {
    let back = Rect::from_min_size(pos, vec2(90.0, 26.0));
    let br = click(ui, back, id);
    text(painter, pos2(back.left(), back.center().y), Align2::LEFT_CENTER, "←  home", f(13.0, Fam::Mono), if br.hovered() { th::TEXT } else { th::MUTED }, 0.0, None);
    tip(ui, &br, "back (esc)");
    if br.clicked() {
        app.now_view = false;
    }
}

fn now_playing(app: &mut App, ui: &mut Ui) {
    let Some(t) = app.now.clone() else { return };
    let full = ui.max_rect();
    let painter = ui.painter().clone();
    let pal = th::palette_for(&t.id);
    // the big poster on the left only when the window is wide enough
    let show_poster = full.width() >= 920.0;
    let split = if show_poster { (full.width() * 0.56).round().min(full.width() - 440.0) } else { 0.0 };
    let left = Rect::from_min_max(full.min, pos2(full.left() + split, full.bottom()));
    let right = Rect::from_min_max(pos2(left.right(), full.top()), full.max);
    painter.rect_filled(right, CornerRadius::ZERO, th::NP_RIGHT);

    // ----- left: poster -----
    if show_poster {
        painter.rect_filled(left, CornerRadius::ZERO, th::NP_LEFT);
        let lp = painter.with_clip_rect(left);
        let m = 56.0;
        if app.settings.np_back_left {
            back_home(app, ui, &lp, left.min + vec2(m, 36.0), "np-home-left");
        }
        label(&lp, left.min + vec2(m + 4.0, 96.0), Align2::LEFT_TOP, "side a", th::TEXT);
        label(&lp, pos2(left.left() + m + 14.0, left.top() + left.height() * 0.58), Align2::LEFT_TOP, &format!("track {:02}", app.queue_pos + 1), th::TEXT);
        if let Some(al) = &t.album {
            let al: String = al.chars().take(18).collect();
            let ar = label(&lp, pos2(left.right() - m, left.top() + left.height() * 0.33), Align2::RIGHT_TOP, &al, th::TEXT);
            let r = click(ui, ar.expand(4.0), "np-album");
            tip(ui, &r, "open album");
            if r.clicked() {
                app.open_album_of(&t);
            }
        }

        let title = t.title.to_lowercase();
        let words: Vec<&str> = title.split_whitespace().collect();
        let (top_w, bot_w) = if words.len() <= 1 {
            (title.clone(), String::new())
        } else {
            let h = words.len().div_ceil(2);
            (words[..h].join(" "), words[h..].join(" "))
        };
        let max_w = left.width() - m * 2.0;
        let base = ((left.height() * 0.14).clamp(40.0, 110.0) / 4.0).floor() * 4.0;
        let big = |s: &str| {
            let w = th::measure(&lp, s, f(base, Fam::Light), -base * 0.04).x;
            // whole 4 px steps, so only a few sizes ever get rasterized
            ((base * (max_w * 0.92 / w.max(1.0))).clamp(28.0, base) / 4.0).floor() * 4.0
        };

        let side = (left.width() * 0.56).min(left.height() * 0.6);
        let art_rect = Rect::from_center_size(left.center() + vec2(left.width() * 0.08, 0.0), vec2(side, side));
        let c = app.art.get(&t.id, || t.cover_url());
        art::paint(&lp, art_rect, c.as_deref(), art::hash(&t.id), 64, pal.accent, &Fam::Mono.family());

        let s1 = big(&top_w);
        text(&lp, left.min + vec2(m - 6.0, 150.0), Align2::LEFT_TOP, &top_w, f(s1, Fam::Light), th::TEXT, -s1 * 0.04, Some(max_w));
        if !bot_w.is_empty() {
            let s2 = big(&bot_w);
            text(&lp, pos2(left.right() - m, left.bottom() - 60.0), Align2::RIGHT_BOTTOM, &bot_w, f(s2, Fam::Light), th::TEXT, -s2 * 0.04, Some(max_w));
        }
        if left.height() > 560.0 {
            let mut x = left.left() + m;
            for ch in "TUNEBOX".chars() {
                let c = pos2(x + 13.0, left.bottom() - 74.0);
                lp.circle_stroke(c, 13.0, Stroke::new(1.0, th::MUTED));
                text(&lp, c, Align2::CENTER_CENTER, &ch.to_string(), f(11.0, Fam::MonoMed), th::TEXT, 0.0, None);
                x += 31.0;
            }
        }
    }

    // ----- right: details + controls -----
    // everything shrinks a little in short or narrow windows
    let h = right.height();
    let compact = h < 820.0 || right.width() < 560.0;
    let tiny = h < 640.0;
    let mx = if right.width() < 600.0 { 24.0 } else { 48.0 };
    let rx = right.left() + mx;
    let rw = right.width() - mx * 2.0;
    let top_y = right.top() + if compact { 30.0 } else { 36.0 };
    if !app.settings.np_back_left || !show_poster {
        back_home(app, ui, &painter, pos2(rx, top_y), "np-home");
    }
    let fs = app.is_fullscreen();
    let (fsr, fsc) = bracket_right(ui, &painter, pos2(right.right() - mx, top_y + 13.0), if fs { "exit full screen" } else { "full screen" }, th::MUTED, false, "np-fs");
    if fsc {
        app.toggle_fullscreen();
    }
    if fsr.left() - 20.0 - (rx + 100.0) > 110.0 {
        label(&painter, pos2(fsr.left() - 20.0, top_y + 13.0), Align2::RIGHT_CENTER, if app.state == State::Loading { "loading" } else { "now playing" }, th::MUTED);
    }

    let mut y = top_y + if compact { 46.0 } else { 60.0 };
    // no poster: a small cover next to the title instead
    let mut tx = rx;
    let mut title_bottom = y;
    if !show_poster && rw >= 420.0 {
        let cs = if compact { 92.0 } else { 120.0 };
        let cr = Rect::from_min_size(pos2(rx, y), vec2(cs, cs));
        cover_tile(app, &painter, cr, &t, None);
        tx = cr.right() + 20.0;
        title_bottom = cr.bottom();
    }
    let tw = rx + rw - tx;
    let tsize = if compact || tw < 380.0 { 32.0 } else { 46.0 };
    let tr = text_wrap(&painter, pos2(tx - 2.0, y), &t.title, f(tsize, Fam::Display), th::TEXT, -tsize * 0.041, tw, 2, Some(tsize * 1.04));
    y = tr.bottom() + 8.0;
    let ar = text(&painter, pos2(tx, y), Align2::LEFT_TOP, &t.artist, f(if compact { 15.0 } else { 17.0 }, Fam::Body), th::MUTED, 0.0, Some(tw * 0.5));
    let aresp = click(ui, ar, "np-artist");
    if aresp.hovered() {
        painter.line_segment([ar.left_bottom(), ar.right_bottom()], Stroke::new(1.0, th::MUTED));
    }
    if aresp.clicked() && !t.artist.is_empty() {
        let a = t.artist.clone();
        app.start_search(&a);
    }
    if let Some(al) = &t.album {
        let alr = text(&painter, pos2(ar.right(), y), Align2::LEFT_TOP, &format!(" · {al}"), f(if compact { 15.0 } else { 17.0 }, Fam::Body), th::MUTED, 0.0, Some((tw - ar.width()).max(40.0)));
        let r = click(ui, alr, "np-album2");
        if r.hovered() {
            painter.line_segment([alr.left_bottom(), alr.right_bottom()], Stroke::new(1.0, th::MUTED));
        }
        if r.clicked() {
            app.open_album_of(&t);
        }
    }
    y = (ar.bottom()).max(title_bottom) + if compact { 22.0 } else { 34.0 };

    if app.settings.visualizer && !tiny {
        let vh = if compact { 50.0 } else { 84.0 };
        visualizer(app, &painter, Rect::from_min_size(pos2(rx, y), vec2(rw, vh)), pal.accent);
        y += vh + if compact { 18.0 } else { 24.0 };
    }

    let pr = Rect::from_min_size(pos2(rx, y), vec2(rw * 0.78, 16.0));
    ascii_progress(app, ui, &painter, pr, 13.0, true, "np-prog");
    let pos = app.position().as_secs();
    text(&painter, pos2(rx, y + 24.0), Align2::LEFT_TOP, &fmt_clock(app.seek_drag.map(|s| s as u64).unwrap_or(pos)), f(12.0, Fam::Mono), th::MUTED, 0.0, None);
    let dur = app.duration.map(|d| fmt_clock(d.as_secs())).unwrap_or_else(|| "-:--".into());
    text(&painter, pos2(rx + rw, y + 24.0), Align2::RIGHT_TOP, &dur, f(12.0, Fam::Mono), th::MUTED, 0.0, None);

    let play_d = if compact { 60.0 } else { 76.0 };
    // keep all five buttons inside the column
    let gap = (if compact { 30.0 } else { 46.0f32 }).min(((rw - play_d) / 4.0 - play_d * 1.05).max(2.0));
    y += if compact { 50.0 + play_d / 2.0 } else { 54.0 + play_d / 2.0 };
    controls(app, ui, &painter, rx + rw / 2.0, y, play_d, pal.accent, Color32::WHITE, gap, "np");
    y += play_d / 2.0 + if compact { 18.0 } else { 24.0 };

    // like + save on the left, volume on the right
    let liked = app.lib.is_liked(&t.id);
    let downloaded = app.lib.local_file(&t.id).is_some();
    let (lr, lc) = bracket(ui, &painter, pos2(rx, y), if liked { "♥ liked" } else { "+ like" }, if liked { th::TEXT } else { th::MUTED }, true, "np-like");
    if lc {
        app.toggle_like(&t);
    }
    let (sr, sc) = bracket(ui, &painter, pos2(lr.right() + 10.0, y), if downloaded { "✓ saved" } else { "v save" }, if downloaded { th::TEXT } else { th::MUTED }, true, "np-save");
    if sc {
        if let Some(p) = app.lib.local_file(&t.id) {
            crate::settings::reveal(&p);
        } else {
            app.download(&t);
        }
    }
    if rx + rw - sr.right() > 190.0 {
        volume(app, ui, &painter, pos2(rx + rw, lr.center().y), "np-vol");
    }
    y = lr.bottom() + if compact { 18.0 } else { 24.0 };

    // tabs
    let mut bx = rx;
    for (s, tab) in [("more like this", NpTab::Similar), ("queue", NpTab::Queue), ("lyrics", NpTab::Lyrics)] {
        let active = app.np_tab == tab;
        let (r, clicked) = bracket(ui, &painter, pos2(bx, y), s, if active { th::TEXT } else { th::MUTED }, false, &format!("np-tab-{s}"));
        if active {
            painter.line_segment([r.left_bottom() + vec2(2.0, 4.0), r.right_bottom() + vec2(-2.0, 4.0)], Stroke::new(2.0, pal.accent));
        }
        bx = r.right() + if rw < 420.0 { 12.0 } else { 22.0 };
        if clicked {
            app.np_tab = tab;
            match tab {
                NpTab::Similar => app.load_similar(&t),
                NpTab::Lyrics => {
                    app.lyrics_scrolled = None;
                    app.ensure_lyrics()
                }
                NpTab::Queue => {}
            }
        }
    }
    y += 40.0;

    let panel = Rect::from_min_max(pos2(rx, y), pos2(rx + rw, (right.bottom() - 24.0).max(y + 40.0)));
    match app.np_tab {
        NpTab::Similar => more_like_this(app, ui, &painter, panel, &t),
        NpTab::Queue => up_next(app, ui, &painter, panel),
        NpTab::Lyrics => lyrics_panel(app, ui, panel),
    }

    if !app.status.is_empty() && app.status_at.elapsed() < Duration::from_secs(6) {
        text(&painter, pos2(rx, right.bottom() - 6.0), Align2::LEFT_BOTTOM, &format!("> {}", app.status), f(11.5, Fam::Mono), th::MUTED, 0.0, Some(rw));
    }
}

fn visualizer(app: &mut App, painter: &egui::Painter, r: Rect, color: Color32) {
    let n = app.viz.len();
    let [lo, mid, hi] = app.fx.levels();
    let playing = app.state == State::Playing && !app.is_paused();
    let t = app.started.elapsed().as_secs_f32();
    for i in 0..n {
        let x = i as f32 / (n - 1) as f32;
        let band = if x < 0.5 { lo * (1.0 - x * 2.0) + mid * x * 2.0 } else { mid * (2.0 - x * 2.0) + hi * (x * 2.0 - 1.0) * 2.5 };
        let wobble = 0.55 + 0.45 * ((t * (3.0 + i as f32 * 0.37) + i as f32 * 1.3).sin() * 0.5 + 0.5);
        let target = if playing { ((band * 6.0).sqrt() * wobble).clamp(0.05, 1.0) } else { 0.0 };
        let v = &mut app.viz[i];
        *v += (target - *v) * if target > *v { 0.5 } else { 0.12 };
    }
    if app.viz.iter().any(|v| *v > 0.01) {
        // keep animating until the bars have fallen
        painter.ctx().request_repaint();
    }
    let rows = 6;
    let font = f(13.0, Fam::MonoMed);
    let cw = th::measure(painter, "## ", font.clone(), 0.0).x;
    let n_fit = ((r.width() / cw) as usize).min(n);
    let row_h = r.height() / rows as f32;
    for i in 0..n_fit {
        let h = (app.viz[i] * rows as f32).round() as usize;
        let x = r.left() + i as f32 * cw;
        for k in 0..rows {
            let y = r.bottom() - (k + 1) as f32 * row_h;
            let s = if k < h { "##" } else if k == h { ".." } else { continue };
            let c = if k < h { color } else { color.gamma_multiply(0.45) };
            text(painter, pos2(x, y), Align2::LEFT_TOP, s, font.clone(), c, 0.0, None);
        }
    }
}

/// Song covers with titles: songs like the one playing.
fn more_like_this(app: &mut App, ui: &Ui, painter: &egui::Painter, r: Rect, t: &Track) {
    text(painter, pos2(r.right(), r.top() - 30.0), Align2::RIGHT_TOP, "right-click for options", f(11.0, Fam::Mono), th::DIM, 0.0, None);
    let r = Rect::from_min_max(r.min - vec2(0.0, 22.0), r.max);
    let list = match app.similar.get(&t.id) {
        Some(Some(l)) => l.clone(),
        Some(None) => {
            text(painter, r.min + vec2(0.0, 32.0), Align2::LEFT_TOP, "finding similar songs…", f(13.0, Fam::Mono), th::DIM, 0.0, None);
            return;
        }
        None => {
            app.load_similar(t);
            return;
        }
    };
    if list.is_empty() {
        text(painter, r.min + vec2(0.0, 32.0), Align2::LEFT_TOP, "couldn't find similar songs for this one.", f(13.0, Fam::Mono), th::DIM, 0.0, None);
        return;
    }
    let gap = 16.0;
    let (cols, tile) = grid_cols(r.width(), 110.0, gap, 5);
    let tile = tile.min(150.0);
    let cell_h = tile + 50.0;
    let rows = (((r.height() - 30.0) / cell_h) as usize).max(1);
    let shown: Vec<Track> = list.iter().take(cols * rows).cloned().collect();
    for (i, s) in shown.iter().enumerate() {
        let tr = Rect::from_min_size(pos2(r.left() + (i % cols) as f32 * (tile + gap), r.top() + 30.0 + (i / cols) as f32 * cell_h), vec2(tile, tile));
        let resp = click(ui, Rect::from_min_size(tr.min, vec2(tile, tile + 44.0)), ("similar", i));
        let tr = tr.translate(vec2(0.0, if resp.hovered() { -2.0 } else { 0.0 }));
        cover_tile(app, painter, tr, s, None);
        if resp.hovered() {
            app.preload(&[s.id.clone()], true);
            let c = tr.right_bottom() - vec2(22.0, 22.0);
            painter.circle_filled(c, 15.0, th::TEXT);
            icon_play(painter, c + vec2(1.5, 0.0), 11.0, Color32::BLACK);
        }
        text(painter, pos2(tr.left(), tr.bottom() + 8.0), Align2::LEFT_TOP, &s.title, f(14.0, Fam::Display), th::TEXT, -0.2, Some(tile));
        text(painter, pos2(tr.left(), tr.bottom() + 26.0), Align2::LEFT_TOP, &s.artist, f(12.5, Fam::Body), th::MUTED, 0.0, Some(tile));
        if resp.clicked() {
            app.play_at(list.clone(), i);
        }
        resp.context_menu(|ui| track_menu(app, ui, s, &list, i, RowKind::Normal));
    }
}

fn up_next(app: &mut App, ui: &Ui, painter: &egui::Painter, r: Rect) {
    text(painter, pos2(r.right(), r.top() - 30.0), Align2::RIGHT_TOP, "right-click for options", f(11.0, Fam::Mono), th::DIM, 0.0, None);
    let r = Rect::from_min_max(r.min - vec2(0.0, 22.0), r.max);
    let row_h = 60.0;
    let max_rows = (((r.height() - 30.0) / row_h) as usize).max(1);
    let queue = app.queue.clone();
    let items: Vec<(usize, Track)> = queue.iter().cloned().enumerate().skip(app.queue_pos + 1).take(max_rows).collect();
    if items.is_empty() {
        let msg = if app.settings.autoplay_radio { "end of the queue — similar songs will play next." } else { "end of the queue." };
        text(painter, r.min + vec2(0.0, 32.0), Align2::LEFT_TOP, msg, f(13.0, Fam::Mono), th::DIM, 0.0, None);
    }
    for (k, (i, t)) in items.iter().enumerate() {
        let row = Rect::from_min_size(pos2(r.left() - 8.0, r.top() + 30.0 + k as f32 * row_h), vec2(r.width() + 16.0, row_h - 6.0));
        let resp = click(ui, row, ("upnext", *i));
        if ui.rect_contains_pointer(row) || resp.context_menu_opened() {
            painter.rect_filled(row, CornerRadius::same(4), th::CARD);
        }
        let cov = Rect::from_min_size(pos2(r.left(), row.top() + 3.0), vec2(48.0, 48.0));
        cover_tile(app, painter, cov, t, None);
        let tw = r.width() - 140.0;
        text(painter, pos2(cov.right() + 14.0, row.center().y - 1.0), Align2::LEFT_BOTTOM, &t.title, f(15.0, Fam::Display), th::TEXT, -0.2, Some(tw));
        text(painter, pos2(cov.right() + 14.0, row.center().y + 3.0), Align2::LEFT_TOP, &t.artist, f(13.0, Fam::Body), th::MUTED, 0.0, Some(tw));
        if let Some(d) = t.duration_secs {
            text(painter, pos2(r.right(), row.center().y), Align2::RIGHT_CENTER, &fmt_clock(d), f(12.0, Fam::Mono), th::MUTED, 0.0, None);
        }
        if resp.clicked() {
            app.play_at(queue.clone(), *i);
        }
        resp.context_menu(|ui| track_menu(app, ui, t, &queue, *i, RowKind::Queue(*i)));
    }
}

/// Lyrics: scrollable, following the song (word by word when the source
/// has word timing), click a line to jump there.
fn lyrics_panel(app: &mut App, ui: &mut Ui, r: Rect) {
    use crate::lyrics::Lyrics;
    let id = app.now.as_ref().map(|t| t.id.clone()).unwrap_or_default();
    let body = Rect::from_min_max(r.min + vec2(0.0, 4.0), r.max);
    let painter = ui.painter().clone();
    let msg = |s: &str| {
        text(&painter, body.min, Align2::LEFT_TOP, s, f(13.0, Fam::Mono), th::DIM, 0.0, Some(body.width()));
    };
    // take the lyrics out for this frame (no copying), put them back at the end
    let state = app.lyrics.remove(&id);
    let lyr = match &state {
        None | Some(LyricsState::Loading) => {
            msg("looking for lyrics…");
            if let Some(s) = state {
                app.lyrics.insert(id, s);
            }
            return;
        }
        Some(LyricsState::Done(Lyrics::None)) => {
            msg("no lyrics found for this one.");
            app.lyrics.insert(id, state.unwrap());
            return;
        }
        Some(LyricsState::Done(l)) => l,
    };
    text(&painter, pos2(r.right(), r.top() - 30.0), Align2::RIGHT_TOP, &format!("lyrics · {}", lyr.source()), f(11.0, Fam::Mono), th::DIM, 0.0, None);

    let scale = app.settings.lyrics_size as f32 / 100.0;
    let size = (if body.width() < 420.0 { 17.0 } else { 20.0 }) * scale;
    let gap = 12.0 * scale;
    let wrap = (body.width() - 12.0).max(80.0);
    // a hair early feels more in time
    let now = app.position() + Duration::from_millis(120);
    let accent = song_accent(app);
    let font = f(size, Fam::Display);

    // one galley per line, coloured by where the song is
    struct L {
        galley: std::sync::Arc<egui::Galley>,
        start: Option<Duration>,
    }
    let mut lines: Vec<L> = Vec::new();
    let mut cur: Option<usize> = None;
    let fmt = |c: Color32| egui::TextFormat { font_id: font.clone(), color: c, ..Default::default() };
    match lyr {
        Lyrics::Synced { lines: ls, .. } => {
            cur = ls.iter().rposition(|l| l.start <= now);
            for (k, l) in ls.iter().enumerate() {
                let dist = cur.map(|c| (k as isize - c as isize).unsigned_abs()).unwrap_or(k + 1) as f32;
                let fade = (1.0 - dist * 0.1).max(0.4);
                let mut job = egui::text::LayoutJob::default();
                job.wrap.max_width = wrap;
                let txt = if l.text.trim().is_empty() { "♪" } else { l.text.as_str() };
                th::note_text(txt);
                if Some(k) == cur && !l.words.is_empty() {
                    // karaoke: sung letters bright, the rest waiting
                    for w in &l.words {
                        if w.end <= now {
                            job.append(&w.text, 0.0, fmt(th::TEXT));
                        } else if w.start > now {
                            job.append(&w.text, 0.0, fmt(th::MUTED));
                        } else {
                            let span = (w.end.saturating_sub(w.start)).as_secs_f32().max(0.05);
                            let frac = ((now - w.start).as_secs_f32() / span).clamp(0.0, 1.0);
                            let n = w.text.chars().count();
                            let sung = ((frac * n as f32).ceil() as usize).min(n);
                            let (a, b): (String, String) = (w.text.chars().take(sung).collect(), w.text.chars().skip(sung).collect());
                            job.append(&a, 0.0, fmt(accent.lerp_to_gamma(th::TEXT, 0.35)));
                            job.append(&b, 0.0, fmt(th::MUTED));
                        }
                    }
                } else {
                    let c = if Some(k) == cur {
                        th::TEXT
                    } else if cur.is_some_and(|c| k < c) {
                        th::MUTED.gamma_multiply(fade.max(0.55))
                    } else {
                        // still to come: a light grey that's easy to read ahead
                        th::MUTED.lerp_to_gamma(th::TEXT, 0.3).gamma_multiply(fade.max(0.8))
                    };
                    job.append(txt, 0.0, fmt(c));
                }
                lines.push(L { galley: painter.layout_job(job), start: Some(l.start) });
            }
        }
        Lyrics::Plain { lines: ls, .. } => {
            for l in ls {
                th::note_text(l);
                let mut job = egui::text::LayoutJob::default();
                job.wrap.max_width = wrap;
                job.append(if l.trim().is_empty() { " " } else { l }, 0.0, egui::TextFormat { font_id: f(size * 0.85, Fam::Body), color: th::MUTED, ..Default::default() });
                lines.push(L { galley: painter.layout_job(job), start: None });
            }
        }
        Lyrics::None => {}
    }

    // where each line sits
    let mut tops = Vec::with_capacity(lines.len());
    let mut y = 0.0;
    for l in &lines {
        tops.push(y);
        y += l.galley.size().y + gap;
    }
    let content_h = y + body.height() * 0.55;

    // scrolling by hand pauses following for a few seconds
    let over = ui.rect_contains_pointer(body);
    let wheel = over && ui.input(|i| i.smooth_scroll_delta.y != 0.0);
    let grab = over && ui.input(|i| i.pointer.primary_down()) && ui.input(|i| i.pointer.interact_pos()).is_some_and(|p| p.x > body.right() - 14.0);
    if wheel || grab {
        app.lyrics_scrolled = Some(Instant::now());
    }
    let follow = cur.is_some() && app.lyrics_scrolled.is_none_or(|t| t.elapsed() > Duration::from_secs(5));
    let anim_id = Id::unique("lyrics-offset").with(&id);
    let mut area = egui::ScrollArea::vertical().id_salt(("lyrics", &id)).auto_shrink(false);
    if follow {
        let target = (tops[cur.unwrap_or(0)] - body.height() * 0.3).clamp(0.0, (content_h - body.height()).max(0.0));
        let prev: f32 = ui.ctx().data(|d| d.get_temp(anim_id)).unwrap_or(target);
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        let next = if (target - prev).abs() < 0.5 { target } else { prev + (target - prev) * (dt * 9.0).min(1.0) };
        if (target - next).abs() > 0.5 {
            ui.ctx().request_repaint();
        }
        area = area.vertical_scroll_offset(next);
    }

    let mut seek_to: Option<Duration> = None;
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body).layout(egui::Layout::top_down(egui::Align::Min)));
    let out = area.show(&mut child, |ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(body.width(), content_h), Sense::hover());
        let p = ui.painter_at(rect.expand2(vec2(8.0, 0.0)));
        let clip = ui.clip_rect();
        for (k, l) in lines.iter().enumerate() {
            let pos = pos2(rect.left(), rect.top() + tops[k]);
            let row = Rect::from_min_size(pos - vec2(6.0, gap * 0.4), vec2(body.width() + 12.0, l.galley.size().y + gap * 0.8));
            if !clip.intersects(row) {
                continue;
            }
            if let Some(ts) = l.start {
                let resp = click(ui, row, ("lyric", k));
                if resp.hovered() {
                    p.rect_filled(row, CornerRadius::same(4), th::CARD);
                    text(&p, pos2(row.right() - 8.0, row.top() + 6.0), Align2::RIGHT_TOP, &fmt_clock(ts.as_secs()), f(11.0, Fam::Mono), th::DIM, 0.0, None);
                }
                if resp.clicked() {
                    seek_to = Some(ts);
                }
            }
            p.galley(pos, l.galley.clone(), th::TEXT);
        }
    });
    ui.ctx().data_mut(|d| d.insert_temp(anim_id, out.state.clamped_offset().y));

    // paused following: a way back to the current line
    if cur.is_some() && !follow {
        let (_, back) = bracket_right(ui, &painter, pos2(body.right(), body.bottom() - 16.0), "↓ now", th::TEXT, true, "lyrics-now");
        if back {
            app.lyrics_scrolled = None;
        }
    }
    if let Some(s) = state {
        app.lyrics.insert(id, s);
    }
    if let Some(t) = seek_to {
        app.lyrics_scrolled = None;
        app.seek(t);
    }
}
