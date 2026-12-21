//! Album covers as ASCII art.
//!
//! Each cover image is downloaded once and shrunk to a small grid of colour +
//! brightness (bytes, ~25 KB per cover). Drawing turns that grid into
//! characters at whatever size the spot on screen needs, in one of several
//! styles (classic ramp, detailed ramp, blocks, Braille dots, dithered…).
//!
//! In full-colour mode each character takes the cover's own colour at that
//! spot (like asciify.org); otherwise it's tinted with the tile's palette.
//! Until a cover arrives (or if it can't be fetched), a pattern generated
//! from the song id is drawn instead, so every song still has a "cover".

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Color32, FontId, Rect, text::LayoutJob};

/// How characters are chosen.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Ramp(&'static [char]),
    Braille,
    Dither,
}

/// Character styles, picked in settings.
const STYLES: &[(&str, Kind)] = &[
    ("classic", Kind::Ramp(&[' ', '.', ':', '-', '=', '+', '*', 'x', '#', '%', '@'])),
    (
        "detailed",
        Kind::Ramp(&[
            ' ', '.', '\'', '`', '^', '"', ',', ':', ';', 'I', 'l', '!', 'i', '>', '<', '~', '+', '_', '-', '?', ']', '[', '}', '{',
            '1', ')', '(', '|', '/', 't', 'f', 'j', 'r', 'x', 'n', 'u', 'v', 'c', 'z', 'X', 'Y', 'U', 'J', 'C', 'L', 'Q', '0',
            'O', 'Z', 'm', 'w', 'q', 'p', 'd', 'b', 'k', 'h', 'a', 'o', '*', '#', 'M', 'W', '&', '8', '%', 'B', '@', '$',
        ]),
    ),
    ("braille", Kind::Braille),
    ("blocks", Kind::Ramp(&[' ', '░', '░', '▒', '▒', '▓', '▓', '█'])),
    ("dots", Kind::Ramp(&[' ', '.', '·', ':', '•', 'o', 'O', '●'])),
    ("dither", Kind::Dither),
    ("binary", Kind::Ramp(&[' ', ' ', '.', '0', '1', '0', '1'])),
];

pub fn style_names() -> Vec<&'static str> {
    STYLES.iter().map(|(n, _)| *n).collect()
}

static STYLE: AtomicUsize = AtomicUsize::new(0);
static FULL_COLOUR: AtomicBool = AtomicBool::new(true);

pub fn set_style(i: usize) {
    STYLE.store(i.min(STYLES.len() - 1), Ordering::Relaxed);
}
pub fn set_full_colour(on: bool) {
    FULL_COLOUR.store(on, Ordering::Relaxed);
}
pub fn full_colour() -> bool {
    FULL_COLOUR.load(Ordering::Relaxed)
}

thread_local! {
    /// A theme's colour ramp for covers (dark → light), instead of the
    /// cover's own colours.
    static TONE: std::cell::Cell<Option<[Color32; 3]>> = const { std::cell::Cell::new(None) };
}

pub fn set_tone(t: Option<[Color32; 3]>) {
    TONE.with(|c| c.set(t));
}

pub fn tone() -> Option<[Color32; 3]> {
    TONE.with(|c| c.get())
}

/// A colour on a three-stop ramp, 0..1.
fn ramp(t: [Color32; 3], x: f32) -> Color32 {
    let x = x.clamp(0.0, 1.0);
    if x < 0.5 { t[0].lerp_to_gamma(t[1], x * 2.0) } else { t[1].lerp_to_gamma(t[2], (x - 0.5) * 2.0) }
}

const GRID: usize = 80;

/// A cover, shrunk: brightness (0 = background/empty) and colour per cell.
pub struct Cover {
    lum: Vec<u8>,
    rgb: Vec<[u8; 3]>,
    /// Average colour, for the tile behind full-colour art.
    pub avg: [u8; 3],
}

impl Cover {
    #[inline]
    fn at(&self, u: f32, v: f32) -> usize {
        let x = ((u * GRID as f32) as usize).min(GRID - 1);
        let y = ((v * GRID as f32) as usize).min(GRID - 1);
        y * GRID + x
    }
    #[inline]
    fn lum(&self, u: f32, v: f32) -> f32 {
        self.lum[self.at(u, v)] as f32 / 255.0
    }

    /// A dark tile colour that matches the cover.
    pub fn tile_colour(&self) -> Color32 {
        let [r, g, b] = self.avg;
        let m = 0.22;
        Color32::from_rgb((r as f32 * m + 8.0) as u8, (g as f32 * m + 8.0) as u8, (b as f32 * m + 10.0) as u8)
    }
}

#[derive(Clone)]
enum Slot {
    Loading,
    Ready(Arc<Cover>),
    Failed,
}

/// Fetches covers in the background and remembers them.
pub struct ArtStore {
    slots: Arc<Mutex<HashMap<String, Slot>>>,
    queue: Sender<(String, String)>,
}

impl ArtStore {
    pub fn new(ctx: egui::Context) -> Self {
        let slots: Arc<Mutex<HashMap<String, Slot>>> = Arc::default();
        let (tx, rx) = channel::<(String, String)>();
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..3 {
            let rx = rx.clone();
            let slots = slots.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                loop {
                    let job = rx.lock().unwrap_or_else(|e| e.into_inner()).recv();
                    let Ok((id, url)) = job else { return };
                    let slot = match fetch(&url).or_else(|_| fetch(&format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"))) {
                        Ok(c) => Slot::Ready(Arc::new(c)),
                        Err(_) => Slot::Failed,
                    };
                    slots.lock().unwrap_or_else(|e| e.into_inner()).insert(id, slot);
                    ctx.request_repaint();
                }
            });
        }
        Self { slots, queue: tx }
    }

    /// The cover for a song, starting a download the first time it's asked for.
    pub fn get(&self, id: &str, url: impl FnOnce() -> String) -> Option<Arc<Cover>> {
        let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        match slots.get(id) {
            Some(Slot::Ready(c)) => Some(c.clone()),
            Some(Slot::Loading) | Some(Slot::Failed) => None,
            None => {
                let u = url();
                if u.is_empty() {
                    slots.insert(id.to_string(), Slot::Failed);
                } else {
                    slots.insert(id.to_string(), Slot::Loading);
                    let _ = self.queue.send((id.to_string(), u));
                }
                None
            }
        }
    }

    /// Forget covers not in `keep` once the store gets large.
    pub fn trim(&self, keep: &HashSet<String>) {
        let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        if slots.len() > 160 {
            slots.retain(|k, s| keep.contains(k) || matches!(s, Slot::Loading));
        }
    }
}

fn fetch(url: &str) -> Result<Cover, String> {
    let mut resp = crate::net::agent().get(url).call().map_err(|e| e.to_string())?;
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(8 * 1024 * 1024)
        .read_to_vec()
        .map_err(|e| e.to_string())?;
    let img = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
    Ok(cover_from_image(img))
}

/// Turn an image into the colour + brightness grid.
///
/// Brightness is measured as "how different from the cover's background
/// colour (taken from its edges)", so the background becomes empty space and
/// the subject becomes dense characters.
pub fn cover_from_image(img: image::DynamicImage) -> Cover {
    let rgb = img.to_rgb8();
    let (w, h) = rgb.dimensions();
    // YouTube video thumbnails are 4:3 with bars around a 16:9 frame, with
    // song art square in the middle: take the centre square.
    let side = if (w as f32 / h as f32 - 4.0 / 3.0).abs() < 0.05 { h * 3 / 4 } else { w.min(h) };
    let sq = image::imageops::crop_imm(&rgb, (w - side) / 2, (h - side) / 2, side, side).to_image();
    let small = image::imageops::resize(&sq, GRID as u32, GRID as u32, image::imageops::FilterType::Triangle);
    drop(sq);

    let px: Vec<[f32; 3]> = small.pixels().map(|p| [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0]).collect();
    let mut border: Vec<[f32; 3]> = Vec::new();
    for i in 0..GRID {
        for (x, y) in [(i, 0), (i, GRID - 1), (0, i), (GRID - 1, i)] {
            border.push(px[y * GRID + x]);
        }
    }
    let median = |c: usize| {
        let mut v: Vec<f32> = border.iter().map(|p| p[c]).collect();
        v.sort_by(|a, b| a.total_cmp(b));
        v[v.len() / 2]
    };
    let bg = [median(0), median(1), median(2)];
    let raw: Vec<f32> = px
        .iter()
        .map(|p| {
            let d = ((p[0] - bg[0]).powi(2) + (p[1] - bg[1]).powi(2) + (p[2] - bg[2]).powi(2)).sqrt() / 1.732;
            let l = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
            0.7 * d + 0.3 * l
        })
        .collect();
    let mut sorted = raw.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let lo = sorted[sorted.len() * 4 / 100];
    let hi = sorted[sorted.len() * 99 / 100].max(lo + 0.05);
    let lum = raw
        .iter()
        .map(|v| {
            let n = ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
            if n < 0.06 { 0 } else { (n.powf(0.85) * 255.0) as u8 }
        })
        .collect();
    let rgbv: Vec<[u8; 3]> = small.pixels().map(|p| [p[0], p[1], p[2]]).collect();
    let n = rgbv.len().max(1) as u32;
    let sum = rgbv.iter().fold([0u32; 3], |a, p| [a[0] + p[0] as u32, a[1] + p[1] as u32, a[2] + p[2] as u32]);
    Cover { lum, rgb: rgbv, avg: [(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8] }
}

/// Small stable hash of a string (for colours and generated patterns).
pub fn hash(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// A made-up "cover" from a song id: a soft orb, a crescent, rings or waves.
fn generated(seed: u64, u: f32, v: f32) -> f32 {
    let r = |n: u64| ((seed >> (n * 8)) & 0xff) as f32 / 255.0;
    let (cx, cy) = (0.35 + 0.3 * r(1), 0.35 + 0.3 * r(2));
    let (dx, dy) = (u - cx, v - cy);
    let d = (dx * dx + dy * dy).sqrt();
    let speck = ((u * 97.0 + v * 57.0 + r(5) * 11.0).sin() * 43758.545).fract().abs();
    let shape = match seed % 4 {
        0 => (1.0 - d / (0.28 + 0.1 * r(3))).max(0.0),
        1 => {
            let off = (dx - 0.1).hypot(dy - 0.08);
            ((1.0 - d / 0.3).max(0.0) - (1.0 - off / 0.27).max(0.0) * 1.4).max(0.0)
        }
        2 => ((d * (18.0 + 10.0 * r(3))).sin() * 0.5 + 0.5) * (1.0 - d / 0.45).max(0.0),
        _ => {
            let wave = (v - 0.5 - 0.12 * (u * (6.0 + 6.0 * r(3))).sin()).abs();
            (1.0 - wave / 0.16).max(0.0) * (0.6 + 0.4 * (u * 30.0).sin().abs())
        }
    };
    if shape < 0.02 && speck > 0.985 { 0.25 } else { shape.min(1.0) }
}

/// Font size for ASCII art, snapped so only a handful of sizes are ever
/// rasterized (each size adds glyphs to the font texture — that's memory).
fn snap_size(size: f32) -> f32 {
    if size < 12.0 { (size * 2.0).round() / 2.0 } else { size.round() }.clamp(3.0, 40.0)
}

/// 2×4 ordered-dither thresholds (Braille cells and the dither style).
const BAYER: [[f32; 2]; 4] = [[0.06, 0.56], [0.81, 0.31], [0.19, 0.69], [0.94, 0.44]];

/// Draw ASCII art into `rect`, about `cols` characters wide.
///
/// `fg` tints the characters (palette mode) and colours generated patterns;
/// in full-colour mode real covers use their own colours.
pub fn paint(painter: &egui::Painter, rect: Rect, cover: Option<&Cover>, seed: u64, cols: usize, fg: Color32, font: &egui::FontFamily) {
    paint_scaled(painter, rect, rect, cover, seed, cols, fg, font);
}

/// Like [`paint`], but laid out for `rest` and drawn scaled into `shown`:
/// an animated cover keeps one layout (and one font size) instead of
/// re-rasterising glyphs every frame.
#[allow(clippy::too_many_arguments)]
pub fn paint_scaled(painter: &egui::Painter, rest: Rect, shown: Rect, cover: Option<&Cover>, seed: u64, cols: usize, fg: Color32, font: &egui::FontFamily) {
    if rest.width() < 4.0 || cols == 0 || shown.width() < 1.0 {
        return;
    }
    let Some((offset, galley)) = layout_cached(painter, rest.size(), cover, seed, cols, fg, font) else { return };
    let mut shape = egui::Shape::galley(rest.min + offset, galley, fg);
    if (shown.width() - rest.width()).abs() > 0.01 || shown.min != rest.min {
        let k = shown.width() / rest.width();
        shape.transform(egui::emath::TSTransform { scaling: k, translation: shown.min.to_vec2() - rest.min.to_vec2() * k });
    }
    painter.with_clip_rect(shown.intersect(painter.clip_rect())).add(shape);
}

thread_local! {
    /// Laid-out covers, so a cover that's on screen isn't rebuilt every frame.
    static CACHE: std::cell::RefCell<(u64, std::collections::HashMap<u64, (egui::Vec2, std::sync::Arc<egui::Galley>, u64)>)> = Default::default();
}

fn layout_cached(painter: &egui::Painter, size: egui::Vec2, cover: Option<&Cover>, seed: u64, cols: usize, fg: Color32, font: &egui::FontFamily) -> Option<(egui::Vec2, std::sync::Arc<egui::Galley>)> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (size.x.to_bits(), size.y.to_bits(), seed, cols, fg.to_array(), font.to_string()).hash(&mut h);
    (STYLE.load(Ordering::Relaxed), full_colour(), tone().map(|t| t.map(|c| c.to_array()))).hash(&mut h);
    match cover {
        Some(c) => (c as *const Cover as usize, c.rgb.len(), c.avg).hash(&mut h),
        None => 0u8.hash(&mut h),
    }
    let ppp = painter.pixels_per_point();
    ppp.to_bits().hash(&mut h);
    let key = h.finish();
    let hit = CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let frame = c.0;
        c.1.get_mut(&key).map(|e| {
            e.2 = frame;
            (e.0, e.1.clone())
        })
    });
    if hit.is_some() {
        return hit;
    }
    let (offset, galley) = layout(painter, size, cover, seed, cols, fg, font)?;
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        c.0 += 1;
        let frame = c.0;
        if c.1.len() > 120 {
            // forget the ones not used for a while
            let cutoff = frame.saturating_sub(60);
            c.1.retain(|_, e| e.2 >= cutoff);
            if c.1.len() > 120 {
                c.1.clear();
            }
        }
        c.1.insert(key, (offset, galley.clone(), frame));
    });
    Some((offset, galley))
}

fn layout(painter: &egui::Painter, size: egui::Vec2, cover: Option<&Cover>, seed: u64, cols: usize, fg: Color32, font: &egui::FontFamily) -> Option<(egui::Vec2, std::sync::Arc<egui::Galley>)> {
    let rect = Rect::from_min_size(egui::Pos2::ZERO, size);
    let size = snap_size(rect.width() / cols as f32 / 0.6);
    let cell_w = size * 0.6;
    let cell_h = size;
    let cols = ((rect.width() / cell_w).floor() as usize).max(1);
    let rows = ((rect.height() / cell_h).floor() as usize).max(1);
    let font_id = FontId::new(size, font.clone());
    let kind = STYLES[STYLE.load(Ordering::Relaxed).min(STYLES.len() - 1)].1;
    let colour = full_colour() && cover.is_some();

    let mut job = LayoutJob::default();
    let mut run = String::new();
    let mut run_col: Option<Color32> = None;
    let flush = |job: &mut LayoutJob, run: &mut String, col: Option<Color32>| {
        if let (false, Some(c)) = (run.is_empty(), col) {
            job.append(run, 0.0, egui::TextFormat { font_id: font_id.clone(), color: c, line_height: Some(cell_h), ..Default::default() });
            run.clear();
        }
    };

    for y in 0..rows {
        for x in 0..cols {
            let u = (x as f32 + 0.5) / cols as f32;
            let v = (y as f32 + 0.5) / rows as f32;
            let val = match cover {
                Some(c) => c.lum(u, v),
                None => generated(seed, u, v),
            };
            let ch = match kind {
                Kind::Ramp(r) => r[((val * (r.len() - 1) as f32).round() as usize).min(r.len() - 1)],
                Kind::Braille => {
                    // 2 columns × 4 rows of dots per character
                    let mut bits = 0u32;
                    const BIT: [[u32; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];
                    for (dy, row) in BIT.iter().enumerate() {
                        for (dx, bit) in row.iter().enumerate() {
                            let su = (x as f32 + (dx as f32 + 0.5) / 2.0) / cols as f32;
                            let sv = (y as f32 + (dy as f32 + 0.5) / 4.0) / rows as f32;
                            let l = match cover {
                                Some(c) => c.lum(su, sv),
                                None => generated(seed, su, sv),
                            };
                            if l > BAYER[dy][dx] * 0.85 + 0.05 {
                                bits |= bit;
                            }
                        }
                    }
                    if bits == 0 { ' ' } else { char::from_u32(0x2800 + bits).unwrap_or(' ') }
                }
                Kind::Dither => {
                    let t = BAYER[y % 4][x % 2];
                    if val > t {
                        if val > 0.75 { '█' } else { '▓' }
                    } else if val > t * 0.5 {
                        '·'
                    } else {
                        ' '
                    }
                }
            };
            let level = if ch == ' ' { 0.0 } else { val.max(0.25) };
            let tone = tone();
            let col = match (colour, cover) {
                _ if tone.is_some() => {
                    // the theme's colours, by brightness (6 steps keep runs long)
                    let q = (level * 6.0).round() / 6.0;
                    ramp(tone.unwrap_or_default(), q)
                }
                (true, Some(c)) => {
                    let [r, g, b] = c.rgb[c.at(u, v)];
                    // lift dark colours so they read on a dark tile, and round
                    // to 16 steps so neighbouring characters share a run
                    let mx = r.max(g).max(b).max(1) as f32;
                    let lift = ((0.45 + 0.55 * level) * 255.0 / mx).max(1.0);
                    let q = |c: u8| (((c as f32 * lift).min(255.0) as u32 / 16) * 16 + 8).min(255) as u8;
                    Color32::from_rgb(q(r), q(g), q(b))
                }
                _ => {
                    // 6 alpha steps so runs stay long
                    let a = 0.35 + 0.65 * ((level * 6.0).round() / 6.0);
                    fg.gamma_multiply(a)
                }
            };
            // spaces can join whatever run is going
            let col = if ch == ' ' { run_col.unwrap_or(col) } else { col };
            if run_col != Some(col) {
                flush(&mut job, &mut run, run_col);
                run_col = Some(col);
            }
            run.push(ch);
        }
        run.push('\n');
    }
    flush(&mut job, &mut run, run_col);

    let galley = painter.layout_job(job);
    let offset = egui::vec2((rect.width() - cols as f32 * cell_w) / 2.0, (rect.height() - rows as f32 * cell_h) / 2.0);
    Some((offset, galley))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subject_becomes_dense_and_background_empty() {
        let img = image::RgbImage::from_fn(200, 200, |x, y| {
            let d = ((x as f32 - 100.0).powi(2) + (y as f32 - 100.0).powi(2)).sqrt();
            if d < 50.0 { image::Rgb([240, 120, 40]) } else { image::Rgb([10, 10, 12]) }
        });
        let c = cover_from_image(image::DynamicImage::ImageRgb8(img));
        assert!(c.lum(0.5, 0.5) > 0.8);
        assert_eq!(c.lum(0.05, 0.05), 0.0);
        let [r, g, b] = c.rgb[c.at(0.5, 0.5)];
        assert!(r > 200 && g > 90 && b < 80, "centre keeps its orange colour");
    }

    #[test]
    fn sizes_snap() {
        assert_eq!(snap_size(7.3), 7.5);
        assert_eq!(snap_size(13.4), 13.0);
        assert_eq!(snap_size(1.0), 3.0);
    }
}
