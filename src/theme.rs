//! Colours, fonts and small drawing helpers.

use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, FontData, FontDefinitions, FontFamily, FontId, Pos2, Rect, Stroke,
    text::{LayoutJob, TextWrapping},
};

// ---------- colours ----------

pub const BG: Color32 = Color32::from_rgb(0x14, 0x14, 0x14);
pub const SIDEBAR: Color32 = Color32::from_rgb(0x0f, 0x0f, 0x0f);
pub const BAR: Color32 = Color32::from_rgb(0x0c, 0x0c, 0x0c);
pub const CARD: Color32 = Color32::from_rgb(0x1d, 0x1d, 0x1d);
pub const CARD_HI: Color32 = Color32::from_rgb(0x26, 0x26, 0x26);
pub const LINE: Color32 = Color32::from_rgb(0x24, 0x24, 0x24);
pub const TEXT: Color32 = Color32::from_rgb(0xf2, 0xf2, 0xf0);
pub const MUTED: Color32 = Color32::from_rgb(0x8c, 0x8c, 0x8a);
pub const DIM: Color32 = Color32::from_rgb(0x50, 0x50, 0x50);
pub const FAINT: Color32 = Color32::from_rgb(0x34, 0x34, 0x34);
pub const RED: Color32 = Color32::from_rgb(0xff, 0x5a, 0x4e);

/// Accent colours to pick from in settings.
pub const ACCENTS: &[(&str, Color32)] = &[
    ("coral", Color32::from_rgb(0xff, 0x5a, 0x4e)),
    ("electric", Color32::from_rgb(0x5b, 0x6c, 0xff)),
    ("mint", Color32::from_rgb(0x4f, 0xd6, 0xa0)),
    ("pink", Color32::from_rgb(0xff, 0x86, 0xc4)),
    ("amber", Color32::from_rgb(0xff, 0xb0, 0x3b)),
    ("white", Color32::from_rgb(0xf2, 0xf2, 0xf0)),
];
static ACCENT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn set_accent(i: usize) {
    ACCENT.store(i.min(ACCENTS.len() - 1), std::sync::atomic::Ordering::Relaxed);
}

/// The app's accent colour (the "/" in search, playing song, progress bar…).
pub fn accent() -> Color32 {
    ACCENTS[ACCENT.load(std::sync::atomic::Ordering::Relaxed).min(ACCENTS.len() - 1)].1
}
pub const NP_LEFT: Color32 = Color32::from_rgb(0x22, 0x22, 0x22);
pub const NP_RIGHT: Color32 = Color32::from_rgb(0x11, 0x11, 0x11);

/// Colour set for one song's "cover": tile background, characters on the
/// tile, and the accent used on dark screens (now-playing art, play button).
#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Color32,
    pub ink: Color32,
    pub accent: Color32,
}

const fn p(bg: u32, ink: u32, accent: u32) -> Palette {
    const fn c(v: u32) -> Color32 {
        Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }
    Palette { bg: c(bg), ink: c(ink), accent: c(accent) }
}

pub const PALETTES: [Palette; 8] = [
    p(0x2a3cf2, 0xdfe4ff, 0x7c8cff), // electric blue
    p(0xefe8dc, 0xe1463a, 0xff5a4e), // cream + red
    p(0x161b2c, 0x86a0ff, 0x86a0ff), // navy
    p(0xc4532d, 0xffdcc6, 0xff8a5c), // burnt orange
    p(0xff86c4, 0xfff1f8, 0xff86c4), // pink
    p(0x0f4a38, 0xa8f0cf, 0x4fd6a0), // forest
    p(0x5b69cf, 0xe9ecff, 0x9aa6ff), // periwinkle
    p(0x262626, 0xff5a4e, 0xff5a4e), // charcoal + red
];

pub fn palette_for(id: &str) -> Palette {
    PALETTES[(crate::art::hash(id) % PALETTES.len() as u64) as usize]
}

// ---------- fonts ----------

#[derive(Clone, Copy)]
pub enum Fam {
    Display,
    Light,
    Body,
    Medium,
    Mono,
    MonoMed,
}

impl Fam {
    pub fn family(self) -> FontFamily {
        match self {
            Fam::Body => FontFamily::Proportional,
            Fam::Mono => FontFamily::Monospace,
            Fam::Display => FontFamily::Name("display".into()),
            Fam::Light => FontFamily::Name("light".into()),
            Fam::Medium => FontFamily::Name("medium".into()),
            Fam::MonoMed => FontFamily::Name("mono-med".into()),
        }
    }
}

pub fn f(size: f32, fam: Fam) -> FontId {
    FontId::new(size, fam.family())
}

static WANT_EXTRA: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static HAVE_EXTRA: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Note text that's about to be shown: if it has characters our bundled
/// fonts don't cover (Hindi, Punjabi, Japanese, Korean…), the big system
/// fallback fonts get loaded. Until then they stay off (saves ~20 MB).
pub fn note_text(s: &str) {
    use std::sync::atomic::Ordering;
    if HAVE_EXTRA.load(Ordering::Relaxed) || WANT_EXTRA.load(Ordering::Relaxed) {
        return;
    }
    let needs = s.chars().any(|c| {
        let u = c as u32;
        (0x0900..0x2000).contains(&u) || (0x2E80..0xFE00).contains(&u) || (0xFF00..0xFFF0).contains(&u) || u >= 0x20000
    });
    if needs {
        WANT_EXTRA.store(true, Ordering::Relaxed);
    }
}

/// Load the system fallback fonts if some text asked for them.
pub fn load_extra_fonts_if_needed(ctx: &egui::Context) {
    use std::sync::atomic::Ordering;
    if WANT_EXTRA.load(Ordering::Relaxed) && !HAVE_EXTRA.swap(true, Ordering::Relaxed) {
        install_fonts_with(ctx, true);
    }
}

pub fn install_fonts(ctx: &egui::Context) {
    install_fonts_with(ctx, false);
}

fn install_fonts_with(ctx: &egui::Context, extra: bool) {
    let mut fonts = FontDefinitions::default();
    let add = |fonts: &mut FontDefinitions, name: &str, data: &'static [u8]| {
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(data)));
    };
    add(&mut fonts, "inter", include_bytes!("../assets/fonts/Inter-Regular.ttf"));
    add(&mut fonts, "inter-medium", include_bytes!("../assets/fonts/Inter-Medium.ttf"));
    add(&mut fonts, "inter-display", include_bytes!("../assets/fonts/InterDisplay-Bold.ttf"));
    add(&mut fonts, "inter-light", include_bytes!("../assets/fonts/InterDisplay-Light.ttf"));
    add(&mut fonts, "jbm", include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"));
    add(&mut fonts, "jbm-medium", include_bytes!("../assets/fonts/JetBrainsMono-Medium.ttf"));
    // Braille dots at JetBrains Mono's width, for the braille ASCII style
    add(&mut fonts, "braille", include_bytes!("../assets/fonts/TuneboxBraille.ttf"));

    // Song titles can be in any script. Borrow system fonts as fallbacks
    // (Hindi/Punjabi, CJK, symbols) if they exist on this machine.
    let mut fallbacks: Vec<String> = Vec::new();
    // small symbol fonts always; the big script fonts only when needed
    for (i, path) in SYSTEM_FALLBACKS.iter().enumerate().filter(|(_, p)| extra || SMALL_FALLBACKS.contains(p)) {
        if let Ok(bytes) = std::fs::read(path) {
            let name = format!("sys{i}");
            fonts.font_data.insert(name.clone(), Arc::new(FontData::from_owned(bytes)));
            fallbacks.push(name);
        }
    }
    let defaults_prop = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let defaults_mono = fonts.families.get(&FontFamily::Monospace).cloned().unwrap_or_default();

    let chain = |first: &str, rest: &[String]| {
        let mut v = vec![first.to_string()];
        v.extend(rest.iter().cloned());
        v.extend(fallbacks.iter().cloned());
        v
    };
    fonts.families.insert(FontFamily::Proportional, chain("inter", &defaults_prop));
    let mono_rest: Vec<String> = std::iter::once("braille".to_string()).chain(defaults_mono.iter().cloned()).collect();
    fonts.families.insert(FontFamily::Monospace, chain("jbm", &mono_rest));
    fonts.families.insert(FontFamily::Name("display".into()), chain("inter-display", &defaults_prop));
    fonts.families.insert(FontFamily::Name("light".into()), chain("inter-light", &defaults_prop));
    fonts.families.insert(FontFamily::Name("medium".into()), chain("inter-medium", &defaults_prop));
    fonts.families.insert(FontFamily::Name("mono-med".into()), chain("jbm-medium", &mono_rest));
    ctx.set_fonts(fonts);
}

#[cfg(windows)]
const SMALL_FALLBACKS: &[&str] = &[r"C:\Windows\Fonts\seguisym.ttf"];
#[cfg(not(windows))]
const SMALL_FALLBACKS: &[&str] = &[];

#[cfg(windows)]
const SYSTEM_FALLBACKS: &[&str] = &[
    r"C:\Windows\Fonts\Nirmala.ttc",
    r"C:\Windows\Fonts\NirmalaUI.ttf",
    r"C:\Windows\Fonts\YuGothM.ttc",
    r"C:\Windows\Fonts\malgun.ttf",
    r"C:\Windows\Fonts\seguisym.ttf",
];
#[cfg(target_os = "android")]
const SYSTEM_FALLBACKS: &[&str] = &[
    "/system/fonts/NotoSansDevanagariUI-VF.ttf",
    "/system/fonts/NotoSansDevanagari-VF.ttf",
    "/system/fonts/NotoSansDevanagariUI-Regular.ttf",
    "/system/fonts/NotoSansGurmukhiUI-VF.ttf",
    "/system/fonts/NotoSansGurmukhiUI-Regular.ttf",
    "/system/fonts/NotoSansCJK-Regular.ttc",
    "/system/fonts/NotoSansSymbols-Regular-Subsetted.ttf",
];
#[cfg(all(not(windows), not(target_os = "android")))]
const SYSTEM_FALLBACKS: &[&str] = &[
    "/usr/share/fonts/truetype/noto/NotoSansDevanagari-Regular.ttf",
    "/usr/share/fonts/noto/NotoSansDevanagari-Regular.ttf",
    "/usr/share/fonts/truetype/noto/NotoSansGurmukhi-Regular.ttf",
    "/usr/share/fonts/noto/NotoSansGurmukhi-Regular.ttf",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
];

pub fn style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        s.visuals = egui::Visuals::dark();
        s.visuals.panel_fill = BG;
        s.visuals.window_fill = CARD;
        s.visuals.extreme_bg_color = CARD;
        s.visuals.selection.bg_fill = RED.gamma_multiply(0.45);
        s.visuals.selection.stroke = Stroke::new(1.0, RED);
        s.visuals.text_cursor.stroke = Stroke::new(2.0, RED);
        s.visuals.override_text_color = Some(TEXT);
        s.spacing.item_spacing = egui::vec2(0.0, 0.0);
        s.spacing.scroll.bar_width = 6.0;
        s.spacing.scroll.floating = true;
        s.interaction.selectable_labels = false;
        use egui::TextStyle;
        s.text_styles = [
            (TextStyle::Body, f(14.0, Fam::Body)),
            (TextStyle::Button, f(14.0, Fam::Body)),
            (TextStyle::Small, f(11.5, Fam::Mono)),
            (TextStyle::Monospace, f(13.0, Fam::Mono)),
            (TextStyle::Heading, f(20.0, Fam::Display)),
        ]
        .into();
        s.spacing.menu_margin = egui::Margin::same(6);
        s.spacing.button_padding = egui::vec2(10.0, 4.0);
        s.visuals.menu_corner_radius = egui::CornerRadius::same(8);
        s.visuals.window_stroke = Stroke::new(1.0, LINE);
        s.visuals.widgets.hovered.weak_bg_fill = CARD_HI;
        s.visuals.widgets.hovered.bg_fill = CARD_HI;
    });
}

// ---------- text ----------

fn job(s: &str, font: FontId, color: Color32, tracking: f32) -> LayoutJob {
    note_text(s);
    let mut job = LayoutJob::default();
    job.append(
        s,
        0.0,
        egui::TextFormat { font_id: font, color, extra_letter_spacing: tracking, ..Default::default() },
    );
    job
}

/// One line of text, cut with "…" if wider than `max_w`. Returns its rect.
pub fn text(
    painter: &egui::Painter,
    pos: Pos2,
    anchor: Align2,
    s: &str,
    font: FontId,
    color: Color32,
    tracking: f32,
    max_w: Option<f32>,
) -> Rect {
    let mut j = job(s, font, color, tracking);
    if let Some(w) = max_w {
        j.wrap = TextWrapping { max_width: w.max(10.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    }
    let g = painter.layout_job(j);
    let r = anchor.anchor_size(pos, g.size());
    painter.galley(r.min, g, color);
    r
}

/// Text wrapped to `max_w`, at most `rows` lines. Returns its rect.
pub fn text_wrap(
    painter: &egui::Painter,
    pos: Pos2,
    s: &str,
    font: FontId,
    color: Color32,
    tracking: f32,
    max_w: f32,
    rows: usize,
    line_height: Option<f32>,
) -> Rect {
    let mut j = LayoutJob::default();
    j.append(
        s,
        0.0,
        egui::TextFormat { font_id: font, color, extra_letter_spacing: tracking, line_height, ..Default::default() },
    );
    j.wrap = TextWrapping { max_width: max_w, max_rows: rows, break_anywhere: false, overflow_character: Some('…') };
    let g = painter.layout_job(j);
    let r = Rect::from_min_size(pos, g.size());
    painter.galley(pos, g, color);
    r
}

/// Lay out wrapped text without drawing it (to measure, then place).
pub fn layout_wrap(
    painter: &egui::Painter,
    s: &str,
    font: FontId,
    color: Color32,
    tracking: f32,
    max_w: f32,
    rows: usize,
    line_height: Option<f32>,
) -> Arc<egui::Galley> {
    let mut j = LayoutJob::default();
    j.append(
        s,
        0.0,
        egui::TextFormat { font_id: font, color, extra_letter_spacing: tracking, line_height, ..Default::default() },
    );
    j.wrap = TextWrapping { max_width: max_w, max_rows: rows, break_anywhere: false, overflow_character: Some('…') };
    painter.layout_job(j)
}

pub fn measure(painter: &egui::Painter, s: &str, font: FontId, tracking: f32) -> egui::Vec2 {
    painter.layout_job(job(s, font, TEXT, tracking)).size()
}

/// "UPPERCASE MONO LABEL" with wide letter spacing.
pub fn label(painter: &egui::Painter, pos: Pos2, anchor: Align2, s: &str, color: Color32) -> Rect {
    text(painter, pos, anchor, &s.to_uppercase(), f(11.0, Fam::MonoMed), color, 2.2, None)
}
