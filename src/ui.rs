//! All drawing. Mostly hand-painted so it can look like the design:
//! flat dark panels, bold Inter headlines, mono labels and ASCII everywhere
//! (covers, progress bars, volume, visualizer, bracket buttons).

use std::time::Duration;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, Id, Pos2, Rect, Response, Sense, Shape,
    Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

use crate::art;
use crate::theme::{self as th, Fam, f, label, text, text_wrap};
use crate::track::{Track, fmt_clock};
use crate::{App, LyricsState, Page, Repeat, State};

const SIDEBAR_W: f32 = 232.0;
const BAR_H: f32 = 88.0;
const PAD: f32 = 32.0;

pub fn draw(app: &mut App, ui: &mut Ui) {
    keyboard(app, ui);

    if app.now_view && app.now.is_some() {
        egui::CentralPanel::no_frame().show(ui, |ui| now_playing(app, ui));
        return;
    }

    egui::Panel::bottom("player")
        .exact_size(BAR_H)
        .frame(egui::Frame::new().fill(th::BAR))
        .show(ui, |ui| player_bar(app, ui));
    egui::Panel::left("sidebar")
        .exact_size(SIDEBAR_W)
        .resizable(false)
        .frame(egui::Frame::new().fill(th::SIDEBAR))
        .show(ui, |ui| sidebar(app, ui));
    egui::CentralPanel::no_frame()
        .frame(egui::Frame::new().fill(th::BG))
        .show(ui, |ui| main_area(app, ui));
}

fn keyboard(app: &mut App, ui: &mut Ui) {
    let typing = ui.ctx().memory(|m| m.focused().is_some());
    let (space, slash, esc, left, right) = ui.input(|i| {
        (
            i.key_pressed(egui::Key::Space),
            i.key_pressed(egui::Key::Slash),
            i.key_pressed(egui::Key::Escape),
            i.key_pressed(egui::Key::ArrowLeft),
            i.key_pressed(egui::Key::ArrowRight),
        )
    });
    if typing {
        if esc {
            ui.ctx().memory_mut(|m| m.request_focus(Id::NULL));
        }
        return;
    }
    if space {
        app.toggle_pause();
    }
    if slash {
        app.now_view = false;
        app.focus_search = true;
    }
    if esc && app.now_view {
        app.now_view = false;
    }
    if left || right {
        let p = app.position().as_secs_f32();
        let t = if left { (p - 5.0).max(0.0) } else { p + 5.0 };
        app.seek(Duration::from_secs_f32(t));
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

fn drag(ui: &Ui, rect: Rect, id: impl std::hash::Hash + std::fmt::Debug) -> Response {
    let r = ui.interact(rect, ui.scope_id().with(id), Sense::click_and_drag());
    if r.hovered() || r.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    r
}

/// "[ label ]" button in mono, outlined.
fn bracket(ui: &Ui, painter: &egui::Painter, pos: Pos2, s: &str, color: Color32, outline: bool, id: &str) -> (Rect, bool) {
    let font = f(12.5, Fam::MonoMed);
    let txt = format!("[ {s} ]");
    let size = th::measure(painter, &txt, font.clone(), 0.0) + vec2(if outline { 28.0 } else { 0.0 }, if outline { 20.0 } else { 0.0 });
    let rect = Rect::from_min_size(pos, size);
    let r = click(ui, rect, id);
    let c = if r.hovered() { th::TEXT } else { color };
    if outline {
        painter.rect_stroke(rect, CornerRadius::same(2), Stroke::new(1.0, if r.hovered() { th::MUTED } else { th::FAINT }), StrokeKind::Inside);
    }
    text(painter, rect.center(), Align2::CENTER_CENTER, &txt, font, c, 0.0, None);
    (rect, r.clicked())
}

/// A square ASCII cover on its palette background.
fn cover_tile(app: &App, painter: &egui::Painter, rect: Rect, t: &Track, tag: Option<&str>) {
    let pal = th::palette_for(&t.id);
    let radius = if rect.width() > 120.0 { 2 } else { 2 };
    painter.rect_filled(rect, CornerRadius::same(radius), pal.bg);
    let cover = app.art.get(&t.id, || t.cover_url());
    let inset = rect.width() * if tag.is_some() { 0.16 } else { 0.08 };
    let art_rect = rect.shrink(inset);
    let cols = if rect.width() < 100.0 { (rect.width() / 4.0) as usize } else { (rect.width() / 6.8) as usize }.clamp(9, 40);
    art::paint(painter, art_rect, cover.as_deref(), art::hash(&t.id), cols, pal.ink, &Fam::Mono.family());
    if let Some(tag) = tag {
        let size = (rect.width() * 0.055).clamp(8.0, 11.0);
        text(painter, rect.min + vec2(10.0, 10.0), Align2::LEFT_TOP, &tag.to_uppercase(), f(size, Fam::MonoMed), pal.ink, 1.6, None);
    }
}

fn tag_for(t: &Track) -> &'static str {
    match (&t.album, t.duration_secs) {
        (Some(_), _) => "album",
        (None, Some(d)) if d > 600 => "mix",
        _ => "single",
    }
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
        painter.circle_filled(r.right_top() + vec2(2.0, -2.0), 5.5, th::RED);
        text(painter, r.right_top() + vec2(2.0, -2.0), Align2::CENTER_CENTER, "1", f(8.0, Fam::MonoMed), Color32::BLACK, 0.0, None);
    }
}

/// Little line icons for the sidebar.
fn nav_icon(painter: &egui::Painter, c: Pos2, which: Page, color: Color32) {
    let st = Stroke::new(1.5, color);
    match which {
        Page::Home => {
            let pts = vec![c + vec2(-7.0, -1.0), c + vec2(0.0, -7.0), c + vec2(7.0, -1.0)];
            painter.add(Shape::line(pts, st));
            painter.rect_stroke(Rect::from_min_max(c + vec2(-5.0, -2.0), c + vec2(5.0, 7.0)), CornerRadius::ZERO, st, StrokeKind::Middle);
        }
        Page::Search => {
            painter.circle_stroke(c + vec2(-1.5, -1.5), 5.0, st);
            painter.line_segment([c + vec2(2.2, 2.2), c + vec2(6.5, 6.5)], st);
        }
        Page::Liked => {
            for dx in [-6.0, -2.5] {
                painter.line_segment([c + vec2(dx, -7.0), c + vec2(dx, 7.0)], st);
            }
            painter.line_segment([c + vec2(1.0, -6.0), c + vec2(6.0, 7.0)], st);
        }
    }
}

// ---------- sidebar ----------

fn sidebar(app: &mut App, ui: &mut Ui) {
    let rect = ui.max_rect();
    let painter = ui.painter().clone();
    painter.line_segment([rect.right_top(), rect.right_bottom()], Stroke::new(1.0, th::LINE));

    // logo: a little red ASCII orb + wordmark
    let logo = Rect::from_min_size(rect.min + vec2(22.0, 28.0), vec2(38.0, 34.0));
    art::paint(&painter, logo, None, 0, 11, th::RED, &Fam::MonoMed.family());
    text(&painter, pos2(logo.right() + 10.0, logo.center().y), Align2::LEFT_CENTER, "tunebox", f(24.0, Fam::Display), th::TEXT, -0.8, None);

    let mut y = rect.top() + 96.0;
    for (page, name) in [(Page::Home, "Home"), (Page::Search, "Search"), (Page::Liked, "Library")] {
        let r = Rect::from_min_size(pos2(rect.left() + 16.0, y), vec2(rect.width() - 32.0, 40.0));
        let resp = click(ui, r, ("nav", name));
        let active = app.page == page;
        if active || resp.hovered() {
            painter.rect_filled(r, CornerRadius::same(6), if active { th::CARD } else { th::BG });
        }
        let col = if active { th::TEXT } else { th::MUTED };
        nav_icon(&painter, pos2(r.left() + 22.0, r.center().y), page, col);
        text(&painter, pos2(r.left() + 44.0, r.center().y), Align2::LEFT_CENTER, name, f(15.0, if active { Fam::Medium } else { Fam::Body }), col, 0.0, None);
        if resp.clicked() {
            if page == Page::Search {
                app.focus_search = true;
            }
            app.go(page);
        }
        y += 44.0;
    }

    y += 30.0;
    label(&painter, pos2(rect.left() + 24.0, y), Align2::LEFT_TOP, "your music", th::DIM);
    y += 30.0;
    let liked_n = app.lib.liked.len();
    let rows = [
        (format!("liked songs  {liked_n}"), Page::Liked),
        ("recently played".to_string(), Page::Home),
    ];
    for (name, page) in rows {
        let r = Rect::from_min_size(pos2(rect.left() + 24.0, y), vec2(rect.width() - 48.0, 28.0));
        let resp = click(ui, r, ("lib", &name));
        text(&painter, pos2(r.left(), r.center().y), Align2::LEFT_CENTER, &name, f(14.5, Fam::Body), if resp.hovered() { th::TEXT } else { th::MUTED }, 0.0, None);
        if resp.clicked() {
            app.go(page);
        }
        y += 30.0;
    }
    // recent searches as quick links
    if !app.last_query.is_empty() {
        let q = app.last_query.clone();
        let r = Rect::from_min_size(pos2(rect.left() + 24.0, y), vec2(rect.width() - 48.0, 28.0));
        let resp = click(ui, r, "lastq");
        text(&painter, pos2(r.left(), r.center().y), Align2::LEFT_CENTER, &format!("“{q}”"), f(14.5, Fam::Body), if resp.hovered() { th::TEXT } else { th::MUTED }, 0.0, Some(r.width()));
        if resp.clicked() {
            app.go(Page::Search);
        }
    }

    // status line at the bottom
    if !app.status.is_empty() && app.status_at.elapsed() < Duration::from_secs(12) {
        let r = Rect::from_min_max(pos2(rect.left() + 24.0, rect.bottom() - 96.0), pos2(rect.right() - 20.0, rect.bottom() - 20.0));
        let g = text_wrap(&painter, r.min, &format!("> {}", app.status), f(11.5, Fam::Mono), th::MUTED, 0.0, r.width(), 5, None);
        let _ = g;
    }
}

// ---------- main area ----------

fn main_area(app: &mut App, ui: &mut Ui) {
    let full = ui.max_rect();
    let top = Rect::from_min_size(full.min, vec2(full.width(), 80.0));
    top_bar(app, ui, top);

    let body = Rect::from_min_max(pos2(full.left(), top.bottom()), full.max);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body));
    egui::ScrollArea::vertical().id_salt(("page", app.page as u8)).auto_shrink(false).show(&mut child, |ui| match app.page {
        Page::Home => home(app, ui),
        Page::Search => search_page(app, ui),
        Page::Liked => liked_page(app, ui),
    });
}

fn top_bar(app: &mut App, ui: &mut Ui, rect: Rect) {
    let painter = ui.painter().clone();
    let cy = rect.center().y + 6.0;
    // back / forward
    for (i, (glyph, enabled)) in [("<", app.can_back()), (">", app.can_forward())].into_iter().enumerate() {
        let c = pos2(rect.left() + PAD + 18.0 + i as f32 * 44.0, cy);
        let r = Rect::from_center_size(c, vec2(36.0, 36.0));
        let resp = click(ui, r, ("nav-arrow", i));
        painter.circle_filled(c, 18.0, if resp.hovered() && enabled { th::CARD_HI } else { th::CARD });
        text(&painter, c, Align2::CENTER_CENTER, glyph, f(15.0, Fam::MonoMed), if enabled { th::TEXT } else { th::DIM }, 0.0, None);
        if resp.clicked() && enabled {
            if i == 0 { app.go_back() } else { app.go_forward() }
        }
    }

    // search pill
    let pill = Rect::from_min_size(pos2(rect.left() + PAD + 104.0, cy - 22.0), vec2((rect.width() - 200.0).min(460.0), 44.0));
    painter.rect_filled(pill, CornerRadius::same(22), th::CARD);
    text(&painter, pos2(pill.left() + 20.0, pill.center().y), Align2::LEFT_CENTER, "/", f(16.0, Fam::MonoMed), th::RED, 0.0, None);
    let edit_rect = Rect::from_min_max(pos2(pill.left() + 40.0, pill.top() + 11.0), pos2(pill.right() - 18.0, pill.bottom() - 9.0));
    let resp = ui.put(
        edit_rect,
        egui::TextEdit::singleline(&mut app.query)
            .frame(egui::Frame::NONE)
            .hint_text(egui::RichText::new("songs, artists, yt links").color(th::DIM).font(f(14.5, Fam::Mono)))
            .font(f(14.5, Fam::Mono))
            .text_color(th::TEXT)
            .margin(egui::Margin::ZERO),
    );
    if app.focus_search {
        resp.request_focus();
        app.focus_search = false;
    }
    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        let q = app.query.clone();
        app.start_search(&q);
    }
    if app.searching {
        let t = app.started.elapsed().as_secs_f32();
        let frames = ["[=   ]", "[ =  ]", "[  = ]", "[   =]", "[  = ]", "[ =  ]"];
        let s = frames[(t * 10.0) as usize % frames.len()];
        text(&painter, pos2(pill.right() + 16.0, pill.center().y), Align2::LEFT_CENTER, s, f(13.0, Fam::Mono), th::RED, 0.0, None);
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
    let inner = w - PAD * 2.0;
    let hero_h = (inner * 0.3).clamp(300.0, 380.0);
    let tile = ((inner - 5.0 * 18.0) / 6.0).max(120.0);
    let picks_rows = if app.picks.is_empty() { 1 } else { app.picks.len().min(12).div_ceil(6) };
    let content_h = 70.0 + hero_h + 60.0 + 50.0 + picks_rows as f32 * (tile + 70.0) + 40.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, content_h), Sense::hover());
    let painter = ui.painter_at(rect);
    let x0 = rect.left() + PAD;
    let mut y = rect.top() + 4.0;

    text(&painter, pos2(x0, y), Align2::LEFT_TOP, greeting(), f(38.0, Fam::Display), th::TEXT, -1.4, None);
    y += 70.0;

    // hero: what's playing, or the last thing you played
    let side_w = (inner * 0.27).clamp(240.0, 360.0);
    let hero = Rect::from_min_size(pos2(x0, y), vec2(inner - side_w - 20.0, hero_h));
    let featured = app.now.clone().or_else(|| app.lib.history.first().cloned());
    hero_card(app, ui, &painter, hero, featured.as_ref());

    // jump back in
    let side = Rect::from_min_size(pos2(hero.right() + 20.0, y), vec2(side_w, hero_h));
    label(&painter, side.min + vec2(0.0, 6.0), Align2::LEFT_TOP, "jump back in", th::MUTED);
    let recent: Vec<Track> = app.lib.history.iter().take(4).cloned().collect();
    let row_h = ((hero_h - 36.0) / 4.0 - 10.0).min(86.0);
    if recent.is_empty() {
        text_wrap(&painter, side.min + vec2(0.0, 40.0), "songs you play show up here.", f(14.0, Fam::Body), th::DIM, 0.0, side_w, 3, None);
    }
    for (i, t) in recent.iter().enumerate() {
        let r = Rect::from_min_size(pos2(side.left(), side.top() + 36.0 + i as f32 * (row_h + 10.0)), vec2(side_w, row_h));
        let resp = click(ui, r, ("jump", i));
        painter.rect_filled(r, CornerRadius::same(2), if resp.hovered() { th::CARD_HI } else { th::CARD });
        cover_tile(app, &painter, Rect::from_min_size(r.min, vec2(row_h, row_h)), t, None);
        let tx = r.left() + row_h + 16.0;
        let tw = r.right() - tx - 12.0;
        text(&painter, pos2(tx, r.center().y - 2.0), Align2::LEFT_BOTTOM, &t.title, f(15.5, Fam::Display), th::TEXT, -0.3, Some(tw));
        text(&painter, pos2(tx, r.center().y + 3.0), Align2::LEFT_TOP, &t.artist, f(13.5, Fam::Body), th::MUTED, 0.0, Some(tw));
        if resp.clicked() {
            app.play_at(recent.clone(), i);
        }
    }
    y += hero_h + 48.0;

    // made for you
    let title = if app.picks_title.is_empty() { "Made for you".to_string() } else { app.picks_title.clone() };
    text(&painter, pos2(x0, y), Align2::LEFT_TOP, &title, f(24.0, Fam::Display), th::TEXT, -0.7, None);
    let (sr, show_all) = (Rect::from_min_size(pos2(rect.right() - PAD - 90.0, y + 4.0), vec2(90.0, 22.0)), !app.picks.is_empty());
    if show_all {
        let resp = click(ui, sr, "showall");
        text(&painter, pos2(sr.right(), sr.center().y), Align2::RIGHT_CENTER, "show all →", f(12.5, Fam::Mono), if resp.hovered() { th::TEXT } else { th::MUTED }, 0.0, None);
        if resp.clicked() {
            app.results = app.picks.clone();
            app.last_query = title.clone();
            app.go(Page::Search);
        }
    }
    y += 50.0;
    if app.picks.is_empty() {
        let msg = if app.picks_loading { "loading…" } else { "couldn't load suggestions — try a search." };
        text(&painter, pos2(x0, y), Align2::LEFT_TOP, msg, f(13.0, Fam::Mono), th::DIM, 0.0, None);
    }
    let picks: Vec<Track> = app.picks.iter().take(12).cloned().collect();
    for (i, t) in picks.iter().enumerate() {
        let (col, row) = (i % 6, i / 6);
        let r = Rect::from_min_size(pos2(x0 + col as f32 * (tile + 18.0), y + row as f32 * (tile + 70.0)), vec2(tile, tile));
        let full = Rect::from_min_size(r.min, vec2(tile, tile + 56.0));
        let resp = click(ui, full, ("pick", i));
        let lift = if resp.hovered() { -3.0 } else { 0.0 };
        let r = r.translate(vec2(0.0, lift));
        cover_tile(app, &painter, r, t, Some(tag_for(t)));
        if resp.hovered() {
            let c = r.right_bottom() - vec2(28.0, 28.0);
            painter.circle_filled(c, 18.0, th::TEXT);
            icon_play(&painter, c + vec2(1.5, 0.0), 13.0, Color32::BLACK);
        }
        text(&painter, pos2(r.left(), r.bottom() + 12.0), Align2::LEFT_TOP, &t.title, f(15.5, Fam::Display), th::TEXT, -0.3, Some(tile));
        text(&painter, pos2(r.left(), r.bottom() + 33.0), Align2::LEFT_TOP, &t.artist, f(13.5, Fam::Body), th::MUTED, 0.0, Some(tile));
        if resp.clicked() {
            app.play_at(picks.clone(), i);
        }
    }
}

fn hero_card(app: &mut App, ui: &Ui, painter: &egui::Painter, r: Rect, t: Option<&Track>) {
    let seed = t.map(|t| art::hash(&t.id)).unwrap_or(7);
    let pal = t.map(|t| th::palette_for(&t.id)).unwrap_or(th::PALETTES[0]);
    painter.rect_filled(r, CornerRadius::same(2), pal.bg);

    // scattered specks, like a night sky of punctuation
    let mut rng = fastrand::Rng::with_seed(seed);
    for _ in 0..34 {
        let p = pos2(r.left() + r.width() * (0.45 + 0.53 * rng.f32()), r.top() + 14.0 + (r.height() - 28.0) * rng.f32());
        let g = [".", ":", "-", "·", "_"][rng.usize(..5)];
        text(painter, p, Align2::CENTER_CENTER, g, f(11.0, Fam::Mono), pal.ink.gamma_multiply(0.7), 0.0, None);
    }
    // art on the right half
    let art_side = (r.height() - 60.0).min(r.width() * 0.42);
    let art_rect = Rect::from_center_size(pos2(r.right() - r.width() * 0.26, r.center().y), vec2(art_side * 1.15, art_side));
    let cover = t.and_then(|t| app.art.get(&t.id, || t.cover_url()));
    art::paint(painter, art_rect, cover.as_deref(), seed, 56, pal.ink, &Fam::Mono.family());

    let x = r.left() + 30.0;
    let text_w = r.width() * 0.5 - 30.0;
    match t {
        Some(t) => {
            let playing = app.now.as_ref().is_some_and(|n| n.id == t.id);
            let kicker = format!("{}  ·  {}", if playing { "now playing" } else { "last played" }, t.artist);
            text(painter, pos2(x, r.top() + 30.0), Align2::LEFT_TOP, &kicker.to_uppercase(), f(11.5, Fam::MonoMed), pal.ink, 2.2, Some(text_w));
            let size = if t.title.chars().count() > 22 { 52.0 } else { 68.0 };
            // title sits just above the buttons
            let g = th::layout_wrap(painter, &t.title, f(size, Fam::Display), Color32::WHITE, -size * 0.045, text_w, 2, Some(size * 0.98));
            painter.galley(pos2(x - 3.0, r.bottom() - 104.0 - g.size().y), g, Color32::WHITE);
            // play + save
            let c = pos2(x + 26.0, r.bottom() - 54.0);
            let pr = Rect::from_center_size(c, vec2(52.0, 52.0));
            let resp = click(ui, pr, "hero-play");
            painter.circle_filled(c, if resp.hovered() { 28.0 } else { 26.0 }, Color32::WHITE);
            let is_playing_now = playing && app.state == State::Playing && !app.is_paused();
            if is_playing_now { icon_pause(painter, c, 16.0, Color32::BLACK) } else { icon_play(painter, c + vec2(2.0, 0.0), 18.0, Color32::BLACK) }
            if resp.clicked() {
                if playing { app.toggle_pause() } else { app.play_at(vec![t.clone()], 0) }
            }
            let liked = app.lib.is_liked(&t.id);
            let (br, clicked) = bracket(ui, painter, pos2(c.x + 46.0, c.y - 18.0), if liked { "✓ saved" } else { "+ save" }, pal.ink, false, "hero-save");
            painter.rect_stroke(br.expand2(vec2(12.0, 9.0)), CornerRadius::ZERO, Stroke::new(1.0, pal.ink.gamma_multiply(0.8)), StrokeKind::Inside);
            if clicked {
                app.toggle_like(t);
            }
        }
        None => {
            text(painter, pos2(x, r.top() + 30.0), Align2::LEFT_TOP, "WELCOME TO TUNEBOX", f(11.5, Fam::MonoMed), pal.ink, 2.2, None);
            let g = th::layout_wrap(painter, "Press / to search", f(68.0, Fam::Display), Color32::WHITE, -3.0, text_w, 2, Some(66.0));
            painter.galley(pos2(x - 3.0, r.bottom() - 100.0 - g.size().y), g, Color32::WHITE);
            let mut cx = x;
            for (i, q) in ["lo-fi", "punjabi", "bollywood", "chill", "90s"].iter().enumerate() {
                let (br, clicked) = bracket(ui, painter, pos2(cx, r.bottom() - 60.0), q, pal.ink, false, &format!("chip{i}"));
                cx = br.right() + 14.0;
                if clicked {
                    app.start_search(q);
                }
            }
        }
    }
}

fn track_rows(app: &mut App, ui: &mut Ui, tracks: &[Track], id: &str) {
    let w = ui.available_width();
    let row_h = 64.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, tracks.len() as f32 * row_h + 40.0), Sense::hover());
    let painter = ui.painter_at(rect);
    let x0 = rect.left() + PAD;
    let inner = w - PAD * 2.0;
    let album_x = x0 + inner * 0.56;
    let mut clicked: Option<usize> = None;
    let mut like: Option<Track> = None;
    let playing_id = app.now.as_ref().map(|t| t.id.clone());
    let t_anim = app.started.elapsed().as_secs_f32();

    for (i, t) in tracks.iter().enumerate() {
        let r = Rect::from_min_size(pos2(x0 - 12.0, rect.top() + i as f32 * row_h), vec2(inner + 24.0, row_h - 4.0));
        let resp = click(ui, r, (id, i));
        let is_now = playing_id.as_deref() == Some(t.id.as_str());
        if resp.hovered() || is_now {
            painter.rect_filled(r, CornerRadius::same(4), if resp.hovered() { th::CARD_HI } else { th::CARD });
        }
        // index, or a tiny ASCII equalizer for the playing song
        let num_c = pos2(x0 + 10.0, r.center().y);
        if is_now && app.state == State::Playing && !app.is_paused() {
            let bars = ["▁", "▃", "▅", "▇"];
            let s: String = (0..3).map(|k| bars[((t_anim * 7.0 + k as f32 * 1.7).sin().abs() * 3.99) as usize]).collect();
            text(&painter, num_c, Align2::CENTER_CENTER, &s, f(12.0, Fam::Mono), th::RED, 0.0, None);
        } else if resp.hovered() {
            icon_play(&painter, num_c, 11.0, th::TEXT);
        } else {
            text(&painter, num_c, Align2::CENTER_CENTER, &format!("{:02}", i + 1), f(12.5, Fam::Mono), if is_now { th::RED } else { th::DIM }, 0.0, None);
        }
        let cov = Rect::from_min_size(pos2(x0 + 34.0, r.top() + 8.0), vec2(row_h - 20.0, row_h - 20.0));
        cover_tile(app, &painter, cov, t, None);
        let tx = cov.right() + 16.0;
        let tw = album_x - tx - 20.0;
        text(&painter, pos2(tx, r.center().y - 1.0), Align2::LEFT_BOTTOM, &t.title, f(15.5, Fam::Medium), if is_now { th::RED } else { th::TEXT }, 0.0, Some(tw));
        text(&painter, pos2(tx, r.center().y + 3.0), Align2::LEFT_TOP, &t.artist, f(13.5, Fam::Body), th::MUTED, 0.0, Some(tw));
        if let Some(al) = &t.album {
            text(&painter, pos2(album_x, r.center().y), Align2::LEFT_CENTER, al, f(13.5, Fam::Body), th::MUTED, 0.0, Some(inner * 0.28));
        }
        // like toggle + duration
        let liked = app.lib.is_liked(&t.id);
        let lr = Rect::from_center_size(pos2(x0 + inner - 86.0, r.center().y), vec2(40.0, 30.0));
        if resp.hovered() || liked {
            let lresp = click(ui, lr, (id, "like", i));
            let s = if liked { "[♥]" } else { "[+]" };
            text(&painter, lr.center(), Align2::CENTER_CENTER, s, f(12.5, Fam::MonoMed), if liked { th::RED } else if lresp.hovered() { th::TEXT } else { th::MUTED }, 0.0, None);
            if lresp.clicked() {
                like = Some(t.clone());
                continue;
            }
        }
        if let Some(d) = t.duration_secs {
            text(&painter, pos2(x0 + inner, r.center().y), Align2::RIGHT_CENTER, &fmt_clock(d), f(12.5, Fam::Mono), th::MUTED, 0.0, None);
        }
        if resp.clicked() {
            clicked = Some(i);
        }
    }
    if let Some(t) = like {
        app.toggle_like(&t);
    } else if let Some(i) = clicked {
        app.play_at(tracks.to_vec(), i);
    }
}

fn page_header(ui: &mut Ui, title: &str, sub: &str) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 92.0), Sense::hover());
    let painter = ui.painter_at(rect);
    text(&painter, pos2(rect.left() + PAD, rect.top() + 4.0), Align2::LEFT_TOP, title, f(38.0, Fam::Display), th::TEXT, -1.4, Some(w - PAD * 2.0));
    label(&painter, pos2(rect.left() + PAD, rect.top() + 58.0), Align2::LEFT_TOP, sub, th::MUTED);
}

fn search_page(app: &mut App, ui: &mut Ui) {
    if app.results.is_empty() && !app.searching {
        page_header(ui, "Search", "type above, or try one of these");
        let w = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(w, 300.0), Sense::hover());
        let painter = ui.painter_at(rect);
        let tiles = ["lo-fi beats", "punjabi hits", "bollywood", "chill", "hip hop", "90s hindi", "indie", "workout"];
        let tw = ((w - PAD * 2.0 - 3.0 * 16.0) / 4.0).max(140.0);
        for (i, q) in tiles.iter().enumerate() {
            let r = Rect::from_min_size(pos2(rect.left() + PAD + (i % 4) as f32 * (tw + 16.0), rect.top() + (i / 4) as f32 * 126.0), vec2(tw, 110.0));
            let resp = click(ui, r, ("genre", i));
            let pal = th::PALETTES[i % th::PALETTES.len()];
            painter.rect_filled(r, CornerRadius::same(2), pal.bg);
            let art_r = Rect::from_min_max(pos2(r.center().x, r.top() + 10.0), r.max - vec2(10.0, 10.0));
            art::paint(&painter, art_r, None, art::hash(q), 26, pal.ink.gamma_multiply(if resp.hovered() { 1.0 } else { 0.75 }), &Fam::Mono.family());
            text(&painter, r.min + vec2(16.0, 14.0), Align2::LEFT_TOP, q, f(20.0, Fam::Display), if pal.bg == th::PALETTES[1].bg { Color32::from_rgb(30, 30, 30) } else { Color32::WHITE }, -0.5, Some(tw * 0.6));
            if resp.clicked() {
                app.start_search(q);
            }
        }
        return;
    }
    let sub = if app.searching { "searching…".to_string() } else { format!("{} songs", app.results.len()) };
    page_header(ui, &format!("“{}”", app.last_query), &sub);
    let results = app.results.clone();
    track_rows(app, ui, &results, "res");
}

fn liked_page(app: &mut App, ui: &mut Ui) {
    let n = app.lib.liked.len();
    page_header(ui, "Liked songs", &format!("{n} songs  ·  saved on this computer"));
    if n == 0 {
        let w = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(w, 200.0), Sense::hover());
        let painter = ui.painter_at(rect);
        text(&painter, pos2(rect.left() + PAD, rect.top() + 10.0), Align2::LEFT_TOP, "press [+] on any song to keep it here.", f(14.0, Fam::Mono), th::DIM, 0.0, None);
        return;
    }
    let liked = app.lib.liked.clone();
    track_rows(app, ui, &liked, "liked");
}

// ---------- ASCII progress bar ----------

/// "=====-----" bar. Returns a seek target when clicked/dragged.
fn ascii_progress(app: &mut App, ui: &Ui, painter: &egui::Painter, r: Rect, size: f32, head: bool, id: &str) {
    let font = f(size, Fam::Mono);
    let cw = th::measure(painter, "=", font.clone(), 0.0).x;
    let n = ((r.width() / cw) as usize).max(10);
    let total = app.duration.map(|d| d.as_secs_f32()).unwrap_or(0.0).max(1.0);
    let pos = app.seek_drag.unwrap_or(app.position().as_secs_f32()).min(total);
    let frac = if app.state == State::Playing { pos / total } else { 0.0 };
    let played = ((frac * n as f32) as usize).min(n);
    let buffered = ((app.buffered() * n as f32) as usize).clamp(played, n);

    let mut job = egui::text::LayoutJob::default();
    let fmt = |c: Color32| egui::TextFormat { font_id: font.clone(), color: c, ..Default::default() };
    let accent = app.now.as_ref().map(|t| th::palette_for(&t.id).accent).unwrap_or(th::RED);
    let accent = if head { accent } else { th::RED };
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

    // left: cover + title
    if let Some(t) = app.now.clone() {
        let cov = Rect::from_min_size(pos2(rect.left() + 24.0, cy - 28.0), vec2(56.0, 56.0));
        let resp = click(ui, cov.union(Rect::from_min_size(cov.right_top(), vec2(200.0, 56.0))), "bar-np");
        cover_tile(app, &painter, cov, &t, None);
        let tw = (rect.width() * 0.22).min(250.0);
        text(&painter, pos2(cov.right() + 14.0, cy - 2.0), Align2::LEFT_BOTTOM, &t.title, f(15.0, Fam::Display), th::TEXT, -0.2, Some(tw));
        let sub = if app.state == State::Loading { "loading…".to_string() } else { t.artist.clone() };
        text(&painter, pos2(cov.right() + 14.0, cy + 3.0), Align2::LEFT_TOP, &sub, f(13.0, Fam::Body), th::MUTED, 0.0, Some(tw));
        if resp.clicked() {
            app.now_view = true;
        }
    } else {
        text(&painter, pos2(rect.left() + 24.0, cy), Align2::LEFT_CENTER, "nothing playing", f(13.0, Fam::Mono), th::DIM, 0.0, None);
    }

    // centre: controls + progress
    let cx = rect.center().x;
    let ctrl_y = cy - 12.0;
    controls(app, ui, &painter, cx, ctrl_y, 40.0, Color32::WHITE, Color32::BLACK, 0.0, "bar");

    let bw = (rect.width() * 0.32).clamp(260.0, 520.0);
    let pr = Rect::from_center_size(pos2(cx, cy + 25.0), vec2(bw, 14.0));
    let pos = app.position().as_secs();
    text(&painter, pos2(pr.left() - 14.0, pr.center().y), Align2::RIGHT_CENTER, &fmt_clock(app.seek_drag.map(|s| s as u64).unwrap_or(pos)), f(11.5, Fam::Mono), th::MUTED, 0.0, None);
    let dur = app.duration.map(|d| fmt_clock(d.as_secs())).unwrap_or_else(|| "-:--".into());
    text(&painter, pos2(pr.right() + 14.0, pr.center().y), Align2::LEFT_CENTER, &dur, f(11.5, Fam::Mono), th::MUTED, 0.0, None);
    ascii_progress(app, ui, &painter, pr, 11.5, false, "bar-prog");

    // right: volume + now playing
    let (npr, np_click) = bracket(ui, &painter, pos2(rect.right() - 24.0 - 150.0, cy - 18.0), "now playing", th::TEXT, true, "np-btn");
    if np_click && app.now.is_some() {
        app.now_view = true;
    }
    volume(app, ui, &painter, pos2(npr.left() - 28.0, cy));
}

fn volume(app: &mut App, ui: &Ui, painter: &egui::Painter, right_center: Pos2) {
    let n = 14;
    let font = f(13.0, Fam::MonoMed);
    let cw = th::measure(painter, "|", font.clone(), 0.0).x;
    let w = cw * n as f32;
    let r = Rect::from_min_size(pos2(right_center.x - w, right_center.y - 10.0), vec2(w, 20.0));
    let filled = (app.lib.volume * n as f32).round() as usize;
    let mut job = egui::text::LayoutJob::default();
    job.append(&"|".repeat(filled), 0.0, egui::TextFormat { font_id: font.clone(), color: th::TEXT, ..Default::default() });
    job.append(&"|".repeat(n - filled), 0.0, egui::TextFormat { font_id: font.clone(), color: th::FAINT, ..Default::default() });
    let g = painter.layout_job(job);
    painter.galley(pos2(r.left(), r.center().y - g.size().y / 2.0), g, th::TEXT);
    text(painter, pos2(r.left() - 10.0, r.center().y), Align2::RIGHT_CENTER, "vol", f(12.0, Fam::Mono), th::MUTED, 0.0, None);
    let resp = drag(ui, r.expand(4.0), "vol");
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
        app.lib.volume = (app.lib.volume + scroll * 0.002).clamp(0.0, 1.0);
        app.apply_volume();
    }
}

/// shuffle · prev · play/pause · next · repeat, centred on `cx`.
fn controls(app: &mut App, ui: &Ui, painter: &egui::Painter, cx: f32, cy: f32, play_d: f32, play_bg: Color32, play_fg: Color32, gap: f32, id: &str) {
    let step = play_d * 1.05 + gap;
    let paused = app.is_paused() || app.state != State::Playing;
    let items: [(f32, &str); 5] = [(-2.0, "shuffle"), (-1.0, "prev"), (0.0, "play"), (1.0, "next"), (2.0, "repeat")];
    for (k, what) in items {
        let c = pos2(cx + k * step, cy);
        let d = if what == "play" { play_d } else { play_d * 0.8 };
        let r = Rect::from_center_size(c, vec2(d, d));
        let resp = click(ui, r, (id, what));
        let hover = resp.hovered();
        let ic = |on: bool| if on { th::RED } else if hover { th::TEXT } else { th::MUTED.gamma_multiply(1.2) };
        let s = play_d * 0.36;
        match what {
            "shuffle" => icon_shuffle(painter, c, s * 1.1, ic(app.shuffle)),
            "prev" => icon_skip(painter, c, s, if hover { th::TEXT } else { th::MUTED.gamma_multiply(1.3) }, false),
            "next" => icon_skip(painter, c, s, if hover { th::TEXT } else { th::MUTED.gamma_multiply(1.3) }, true),
            "repeat" => icon_repeat(painter, c, s * 1.15, ic(app.repeat != Repeat::Off), app.repeat == Repeat::One),
            _ => {
                painter.circle_filled(c, play_d / 2.0 + if hover { 1.5 } else { 0.0 }, play_bg);
                if app.state == State::Loading {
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
        if resp.clicked() {
            match what {
                "shuffle" => app.shuffle = !app.shuffle,
                "prev" => app.prev(),
                "next" => app.next(),
                "repeat" => app.cycle_repeat(),
                _ => app.toggle_pause(),
            }
        }
    }
}

// ---------- now playing ----------

fn now_playing(app: &mut App, ui: &mut Ui) {
    let Some(t) = app.now.clone() else { return };
    let full = ui.max_rect();
    let painter = ui.painter().clone();
    let pal = th::palette_for(&t.id);
    let split = (full.width() * 0.56).round();
    let left = Rect::from_min_max(full.min, pos2(full.left() + split, full.bottom()));
    let right = Rect::from_min_max(pos2(left.right(), full.top()), full.max);
    painter.rect_filled(left, CornerRadius::ZERO, th::NP_LEFT);
    painter.rect_filled(right, CornerRadius::ZERO, th::NP_RIGHT);

    // ----- left: poster -----
    let m = 56.0;
    label(&painter, left.min + vec2(m + 4.0, 96.0), Align2::LEFT_TOP, "side a", th::TEXT);
    label(&painter, pos2(left.left() + m + 14.0, left.top() + left.height() * 0.58), Align2::LEFT_TOP, &format!("track {:02}", app.queue_pos + 1), th::TEXT);
    if let Some(al) = &t.album {
        let al: String = al.chars().take(18).collect();
        label(&painter, pos2(left.right() - m, left.top() + left.height() * 0.33), Align2::RIGHT_TOP, &al, th::TEXT);
    }

    // big lowercase title split across top-left and bottom-right
    let title = t.title.to_lowercase();
    let words: Vec<&str> = title.split_whitespace().collect();
    let (top_w, bot_w) = if words.len() <= 1 {
        (title.clone(), String::new())
    } else {
        let h = words.len().div_ceil(2);
        (words[..h].join(" "), words[h..].join(" "))
    };
    let max_w = left.width() - m * 2.0;
    let big = |s: &str| {
        let base = 110.0;
        let w = th::measure(&painter, s, f(base, Fam::Light), -base * 0.04).x;
        (base * (max_w * 0.92 / w.max(1.0))).clamp(36.0, base)
    };

    // art in the middle
    let side = (left.width() * 0.56).min(left.height() * 0.62);
    let art_rect = Rect::from_center_size(left.center() + vec2(left.width() * 0.08, 0.0), vec2(side, side));
    let cover = app.art.get(&t.id, || t.cover_url());
    art::paint(&painter, art_rect, cover.as_deref(), art::hash(&t.id), 64, pal.accent, &Fam::Mono.family());

    let s1 = big(&top_w);
    text(&painter, left.min + vec2(m - 6.0, 150.0), Align2::LEFT_TOP, &top_w, f(s1, Fam::Light), th::TEXT, -s1 * 0.04, None);
    if !bot_w.is_empty() {
        let s2 = big(&bot_w);
        text(&painter, pos2(left.right() - m, left.bottom() - 60.0), Align2::RIGHT_BOTTOM, &bot_w, f(s2, Fam::Light), th::TEXT, -s2 * 0.04, None);
    }
    // circled letters
    let mut x = left.left() + m;
    for ch in "TUNEBOX".chars() {
        let c = pos2(x + 13.0, left.bottom() - 74.0);
        painter.circle_stroke(c, 13.0, Stroke::new(1.0, th::MUTED));
        text(&painter, c, Align2::CENTER_CENTER, &ch.to_string(), f(11.0, Fam::MonoMed), th::TEXT, 0.0, None);
        x += 31.0;
    }

    // ----- right: details + controls -----
    let rx = right.left() + 48.0;
    let rw = right.width() - 96.0;
    let back = Rect::from_min_size(pos2(rx, right.top() + 36.0), vec2(80.0, 24.0));
    let br = click(ui, back, "np-home");
    text(&painter, pos2(back.left(), back.center().y), Align2::LEFT_CENTER, "←  home", f(13.0, Fam::Mono), if br.hovered() { th::TEXT } else { th::MUTED }, 0.0, None);
    if br.clicked() {
        app.now_view = false;
    }
    label(&painter, pos2(right.right() - 48.0, right.top() + 42.0), Align2::RIGHT_CENTER, if app.state == State::Loading { "loading" } else { "now playing" }, th::MUTED);

    let mut y = right.top() + 96.0;
    let tr = text_wrap(&painter, pos2(rx - 2.0, y), &t.title, f(46.0, Fam::Display), th::TEXT, -1.9, rw, 2, Some(48.0));
    y = tr.bottom() + 10.0;
    let sub = match &t.album {
        Some(al) => format!("{} · {}", t.artist, al),
        None => t.artist.clone(),
    };
    text(&painter, pos2(rx, y), Align2::LEFT_TOP, &sub, f(17.0, Fam::Body), th::MUTED, 0.0, Some(rw));
    y += 58.0;

    // visualizer
    visualizer(app, &painter, Rect::from_min_size(pos2(rx, y), vec2(rw, 84.0)), pal.accent);
    y += 108.0;

    // progress + times
    let pr = Rect::from_min_size(pos2(rx, y), vec2(rw * 0.78, 16.0));
    ascii_progress(app, ui, &painter, pr, 13.0, true, "np-prog");
    let pos = app.position().as_secs();
    text(&painter, pos2(rx, y + 26.0), Align2::LEFT_TOP, &fmt_clock(app.seek_drag.map(|s| s as u64).unwrap_or(pos)), f(12.0, Fam::Mono), th::MUTED, 0.0, None);
    let dur = app.duration.map(|d| fmt_clock(d.as_secs())).unwrap_or_else(|| "-:--".into());
    text(&painter, pos2(rx + rw, y + 26.0), Align2::RIGHT_TOP, &dur, f(12.0, Fam::Mono), th::MUTED, 0.0, None);
    y += 92.0;

    // controls: big accent play button
    controls(app, ui, &painter, rx + rw / 2.0, y, 76.0, pal.accent, Color32::WHITE, 46.0, "np");
    y += 78.0;

    // bracket buttons
    let liked = app.lib.is_liked(&t.id);
    let mut bx = rx;
    let buttons = [
        (if liked { "♥ liked" } else { "+ like" }, "like"),
        ("queue", "queue"),
        ("lyrics", "lyrics"),
        ("v save", "save"),
    ];
    for (s, key) in buttons {
        let active = (key == "lyrics" && app.show_lyrics) || (key == "queue" && !app.show_lyrics) || (key == "like" && liked);
        let (r, clicked) = bracket(ui, &painter, pos2(bx, y), s, if active { th::TEXT } else { th::MUTED }, true, key);
        bx = r.right() + 12.0;
        if clicked {
            match key {
                "like" => app.toggle_like(&t),
                "queue" => app.show_lyrics = false,
                "lyrics" => {
                    app.show_lyrics = true;
                    app.ensure_lyrics();
                }
                _ => app.download(&t),
            }
        }
    }
    y += 64.0;

    let panel = Rect::from_min_max(pos2(rx, y), pos2(rx + rw, right.bottom() - 28.0));
    if app.show_lyrics {
        lyrics_panel(app, &painter, panel);
    } else {
        up_next(app, ui, &painter, panel);
    }

    // status toast
    if !app.status.is_empty() && app.status_at.elapsed() < Duration::from_secs(6) {
        text(&painter, pos2(right.left() + 48.0, right.bottom() - 14.0), Align2::LEFT_BOTTOM, &format!("> {}", app.status), f(11.5, Fam::Mono), th::MUTED, 0.0, Some(rw));
    }
}

fn visualizer(app: &mut App, painter: &egui::Painter, r: Rect, color: Color32) {
    let n = app.viz.len();
    let [lo, mid, hi] = app.levels.get();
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

fn up_next(app: &mut App, ui: &Ui, painter: &egui::Painter, r: Rect) {
    label(painter, r.min, Align2::LEFT_TOP, "up next", th::MUTED);
    let row_h = 60.0;
    let max_rows = (((r.height() - 30.0) / row_h) as usize).max(1);
    let start = app.queue_pos + 1;
    let items: Vec<(usize, Track)> = app.queue.iter().cloned().enumerate().skip(start).take(max_rows).collect();
    if items.is_empty() {
        text(painter, r.min + vec2(0.0, 32.0), Align2::LEFT_TOP, "end of the queue.", f(13.0, Fam::Mono), th::DIM, 0.0, None);
    }
    let mut jump = None;
    for (k, (i, t)) in items.iter().enumerate() {
        let row = Rect::from_min_size(pos2(r.left() - 8.0, r.top() + 30.0 + k as f32 * row_h), vec2(r.width() + 16.0, row_h - 6.0));
        let resp = click(ui, row, ("upnext", *i));
        if resp.hovered() {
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
            jump = Some(*i);
        }
    }
    if let Some(i) = jump {
        app.play_at(app.queue.clone(), i);
    }
}

fn lyrics_panel(app: &App, painter: &egui::Painter, r: Rect) {
    label(painter, r.min, Align2::LEFT_TOP, "lyrics", th::MUTED);
    let body = Rect::from_min_max(r.min + vec2(0.0, 30.0), r.max);
    let p = painter.with_clip_rect(body);
    let id = app.now.as_ref().map(|t| t.id.clone()).unwrap_or_default();
    match app.lyrics.get(&id) {
        None | Some(LyricsState::Loading) => {
            text(&p, body.min, Align2::LEFT_TOP, "looking for lyrics…", f(13.0, Fam::Mono), th::DIM, 0.0, None);
        }
        Some(LyricsState::Done(crate::lyrics::Lyrics::None)) => {
            text(&p, body.min, Align2::LEFT_TOP, "no lyrics found for this one.", f(13.0, Fam::Mono), th::DIM, 0.0, None);
        }
        Some(LyricsState::Done(crate::lyrics::Lyrics::Plain(lines))) => {
            let mut y = body.top();
            for l in lines {
                if y > body.bottom() {
                    break;
                }
                let g = text_wrap(&p, pos2(body.left(), y), l, f(15.0, Fam::Body), th::MUTED, 0.0, body.width(), 2, None);
                y = g.bottom() + 6.0;
            }
        }
        Some(LyricsState::Done(crate::lyrics::Lyrics::Synced(lines))) => {
            let pos = app.position();
            let cur = lines.iter().rposition(|(t, _)| *t <= pos).unwrap_or(0);
            let line_h = 30.0;
            let first = cur.saturating_sub(2);
            for (k, (_, l)) in lines.iter().enumerate().skip(first) {
                let y = body.top() + (k - first) as f32 * line_h;
                if y > body.bottom() {
                    break;
                }
                let (font, color) = if k == cur { (f(19.0, Fam::Display), th::TEXT) } else { (f(16.0, Fam::Body), th::DIM) };
                let s = if l.is_empty() { "♪" } else { l.as_str() };
                text(&p, pos2(body.left(), y), Align2::LEFT_TOP, s, font, color, if k == cur { -0.3 } else { 0.0 }, Some(body.width()));
            }
        }
    }
}

#[allow(dead_code)]
fn _unused(_: Vec2) {}
