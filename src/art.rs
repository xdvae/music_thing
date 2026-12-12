//! Album covers as ASCII art.
//!
//! Each cover image is downloaded once, shrunk to a small brightness grid and
//! kept in memory. Drawing turns that grid into characters from a density ramp
//! (" .:-=+*x#%@") at whatever size the spot on screen needs. Until a cover
//! arrives (or if it can't be fetched), a pattern generated from the song id
//! is drawn instead, so every song still has its own "cover".

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Color32, FontId, Pos2, Rect, text::LayoutJob};

use std::sync::atomic::{AtomicUsize, Ordering};

/// Character sets, each from empty to full. Picked in settings.
pub const CHARSETS: &[(&str, &[char])] = &[
    ("classic", &[' ', '.', ':', '-', '=', '+', '*', 'x', '#', '%', '@']),
    ("blocks", &[' ', '░', '░', '▒', '▒', '▓', '▓', '█']),
    ("dots", &[' ', '.', '·', ':', '•', 'o', 'O', '●']),
    ("binary", &[' ', ' ', '.', '0', '1', '0', '1']),
    ("lines", &[' ', '-', '=', '≡', '#']),
];
static CHARSET: AtomicUsize = AtomicUsize::new(0);

pub fn set_charset(i: usize) {
    CHARSET.store(i.min(CHARSETS.len() - 1), Ordering::Relaxed);
}

fn ramp() -> &'static [char] {
    CHARSETS[CHARSET.load(Ordering::Relaxed).min(CHARSETS.len() - 1)].1
}
const GRID: usize = 64;

/// Brightness grid of one cover, values 0..1 (0 = background / empty).
pub struct Cover {
    pub lum: Vec<f32>, // GRID * GRID
}

impl Cover {
    fn sample(&self, u: f32, v: f32) -> f32 {
        let x = ((u * GRID as f32) as usize).min(GRID - 1);
        let y = ((v * GRID as f32) as usize).min(GRID - 1);
        self.lum[y * GRID + x]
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
        // A few workers so a page of results fills in quickly.
        for _ in 0..4 {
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
                slots.insert(id.to_string(), Slot::Loading);
                let _ = self.queue.send((id.to_string(), url()));
                None
            }
        }
    }

    /// Forget covers not in `keep` once the store gets large.
    pub fn trim(&self, keep: &HashSet<String>) {
        let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        if slots.len() > 400 {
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

/// Turn an image into a brightness grid.
///
/// Instead of plain brightness we measure how different each pixel is from
/// the cover's background colour (taken from its edges). That way the
/// background turns into empty space and the subject turns into dense
/// characters — the "shape on black" look of the design.
pub fn cover_from_image(img: image::DynamicImage) -> Cover {
    let rgb = img.to_rgb8();
    let (w, h) = rgb.dimensions();
    // YouTube video thumbnails are 4:3 with black bars around a 16:9 frame,
    // and song art sits square in the middle: take the centre square.
    let side = if (w as f32 / h as f32 - 4.0 / 3.0).abs() < 0.05 { h * 3 / 4 } else { w.min(h) };
    let x0 = (w - side) / 2;
    let y0 = (h - side) / 2;
    let sq = image::imageops::crop_imm(&rgb, x0, y0, side, side).to_image();
    let small = image::imageops::resize(&sq, GRID as u32, GRID as u32, image::imageops::FilterType::Triangle);

    let px: Vec<[f32; 3]> = small
        .pixels()
        .map(|p| [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0])
        .collect();

    // Background colour = median of the border pixels, per channel.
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
            0.75 * d + 0.25 * l
        })
        .collect();

    // Auto-levels between the 4th and 99th percentile.
    let mut sorted = raw.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let lo = sorted[sorted.len() * 4 / 100];
    let hi = sorted[sorted.len() * 99 / 100].max(lo + 0.05);
    let lum = raw
        .iter()
        .map(|v| {
            let n = ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
            if n < 0.07 { 0.0 } else { n.powf(0.85) }
        })
        .collect();
    Cover { lum }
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
        2 => {
            let ring = ((d * (18.0 + 10.0 * r(3))).sin() * 0.5 + 0.5) * (1.0 - d / 0.45).max(0.0);
            ring
        }
        _ => {
            let wave = (v - 0.5 - 0.12 * (u * (6.0 + 6.0 * r(3))).sin()).abs();
            (1.0 - wave / 0.16).max(0.0) * (0.6 + 0.4 * (u * 30.0).sin().abs())
        }
    };
    if shape < 0.02 && speck > 0.985 { 0.25 } else { shape.min(1.0) }
}

/// Draw ASCII art into `rect`.
///
/// `cols` is how many characters wide it is; the font size and row count
/// follow from that. Brighter cells get denser characters and fuller colour.
pub fn paint(
    painter: &egui::Painter,
    rect: Rect,
    cover: Option<&Cover>,
    seed: u64,
    cols: usize,
    fg: Color32,
    font: &egui::FontFamily,
) {
    if rect.width() < 4.0 || cols == 0 {
        return;
    }
    // JetBrains Mono: advance ≈ 0.6 em; rows a little taller than wide.
    let cell_w = rect.width() / cols as f32;
    let size = cell_w / 0.6;
    let cell_h = size * 1.0;
    let rows = ((rect.height() / cell_h).floor() as usize).max(1);
    let font_id = FontId::new(size, font.clone());

    let ramp = ramp();
    let top = ramp.len() - 1;
    let mut job = LayoutJob::default();
    let mut run = String::new();
    let mut run_level: usize = usize::MAX;
    let push = |job: &mut LayoutJob, run: &mut String, level: usize| {
        if run.is_empty() {
            return;
        }
        let a = 0.35 + 0.65 * (level as f32 / top as f32);
        let color = fg.gamma_multiply(a);
        job.append(run, 0.0, egui::TextFormat { font_id: font_id.clone(), color, line_height: Some(cell_h), ..Default::default() });
        run.clear();
    };

    for y in 0..rows {
        for x in 0..cols {
            let u = (x as f32 + 0.5) / cols as f32;
            let v = (y as f32 + 0.5) / rows as f32;
            let val = match cover {
                Some(c) => c.sample(u, v),
                None => generated(seed, u, v),
            };
            let level = ((val * top as f32).round() as usize).min(top);
            if level != run_level {
                push(&mut job, &mut run, run_level.min(top));
                run_level = level;
            }
            run.push(ramp[level]);
        }
        run.push('\n');
    }
    push(&mut job, &mut run, run_level.min(top));

    let galley = painter.layout_job(job);
    let pos = Pos2::new(rect.left(), rect.top() + (rect.height() - rows as f32 * cell_h) / 2.0);
    painter.with_clip_rect(rect).galley(pos, galley, fg);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subject_becomes_dense_and_background_empty() {
        // Black square with a white disc in the middle.
        let img = image::RgbImage::from_fn(200, 200, |x, y| {
            let d = ((x as f32 - 100.0).powi(2) + (y as f32 - 100.0).powi(2)).sqrt();
            if d < 50.0 { image::Rgb([240, 230, 220]) } else { image::Rgb([10, 10, 12]) }
        });
        let c = cover_from_image(image::DynamicImage::ImageRgb8(img));
        assert!(c.sample(0.5, 0.5) > 0.8);
        assert_eq!(c.sample(0.05, 0.05), 0.0);
    }
}
