//! Lyrics from several free sources, no sign-in needed:
//!
//! | source | what it gives |
//! |---|---|
//! | BetterLyrics (lyrics-api.boidu.dev) | word-by-word timing (TTML) |
//! | Unison (unison.betterlyrics.org) | word or line timing, found by video id |
//! | LRCLIB | line timing |
//! | SimpMusic | line / word timing, by video id |
//! | NetEase Cloud Music | line timing, good for Asian songs |
//! | YouTube Music | plain text |
//!
//! All are asked at the same time. The first answer shows right away and a
//! better one (word timing > line timing > plain) replaces it when it comes.

use std::time::Duration;

use serde_json::Value;

use crate::track::Track;

#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub start: Duration,
    pub end: Duration,
    /// Includes the space after it, if any.
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub start: Duration,
    pub end: Option<Duration>,
    pub text: String,
    /// Word timing, when the source has it.
    pub words: Vec<Word>,
}

#[derive(Clone, Debug)]
pub enum Lyrics {
    Synced { lines: Vec<Line>, source: &'static str },
    Plain { lines: Vec<String>, source: &'static str },
    None,
}

impl Lyrics {
    /// Higher is better: word timing 3, line timing 2, plain 1, none 0.
    pub fn rank(&self) -> u8 {
        match self {
            Lyrics::Synced { lines, .. } if lines.iter().any(|l| !l.words.is_empty()) => 3,
            Lyrics::Synced { .. } => 2,
            Lyrics::Plain { .. } => 1,
            Lyrics::None => 0,
        }
    }
    pub fn source(&self) -> &'static str {
        match self {
            Lyrics::Synced { source, .. } | Lyrics::Plain { source, .. } => source,
            Lyrics::None => "",
        }
    }
}

pub const SOURCES: &[&str] = &["BetterLyrics", "Unison", "LRCLIB", "SimpMusic", "NetEase", "YouTube Music"];

/// Ask every source at once; `found` is called with each answer as it arrives.
pub fn fetch_all(t: &Track, only: Option<&'static str>, found: impl Fn(Lyrics) + Send + Sync + 'static) {
    let found = std::sync::Arc::new(found);
    let mut handles = Vec::new();
    for &src in SOURCES {
        if only.is_some_and(|o| o != src) {
            continue;
        }
        let t = t.clone();
        let found = found.clone();
        handles.push(std::thread::spawn(move || {
            let r = match src {
                "BetterLyrics" => better_lyrics(&t),
                "Unison" => unison(&t),
                "LRCLIB" => lrclib(&t),
                "SimpMusic" => simpmusic(&t),
                "NetEase" => netease(&t),
                _ => crate::ytmusic::lyrics(&t.id).map(|p| plain(&p, "YouTube Music")),
            };
            if let Some(l) = r.filter(|l| l.rank() > 0) {
                found(l);
            }
        }));
    }
    for h in handles {
        let _ = h.join();
    }
}

// ---------- providers ----------

fn get_json(url: &str, query: &[(&str, String)]) -> Option<Value> {
    let mut req = crate::net::agent().get(url).header("User-Agent", "tunebox (+https://github.com/xdvae/music_thing)");
    for (k, v) in query {
        if !v.is_empty() {
            req = req.query(*k, v);
        }
    }
    req.call().ok()?.body_mut().with_config().limit(8 << 20).read_json().ok()
}

fn better_lyrics(t: &Track) -> Option<Lyrics> {
    let v = get_json(
        "https://lyrics-api.boidu.dev/getLyrics",
        &[
            ("s", clean_title(&t.title)),
            ("a", t.artist.clone()),
            ("d", t.duration_secs.map(|d| d.to_string()).unwrap_or_default()),
            ("al", t.album.clone().unwrap_or_default()),
        ],
    )?;
    let ttml = v.get("ttml").and_then(Value::as_str)?;
    synced(parse_ttml(ttml), "BetterLyrics")
}

fn unison(t: &Track) -> Option<Lyrics> {
    let mut tries: Vec<Vec<(&str, String)>> = vec![vec![("v", t.id.clone())]];
    if !t.artist.is_empty() {
        tries.push(vec![
            ("song", clean_title(&t.title)),
            ("artist", t.artist.clone()),
            ("duration", t.duration_secs.map(|d| d.to_string()).unwrap_or_default()),
        ]);
    }
    for q in tries {
        let Some(v) = get_json("https://unison.betterlyrics.org/lyrics", &q) else { continue };
        if v.get("success").and_then(Value::as_bool) != Some(true) {
            continue;
        }
        let Some(text) = v.pointer("/data/lyrics").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let fmt = v.pointer("/data/format").and_then(Value::as_str).unwrap_or("");
        if fmt.eq_ignore_ascii_case("ttml") || text.starts_with("<tt") {
            return synced(parse_ttml(text), "Unison");
        }
        return Some(any_text(text, "Unison"));
    }
    None
}

fn lrclib(t: &Track) -> Option<Lyrics> {
    let title = clean_title(&t.title);
    let agent = crate::net::agent();
    let mut req = agent.get("https://lrclib.net/api/get").query("track_name", &title).query("artist_name", &t.artist);
    if let Some(d) = t.duration_secs {
        req = req.query("duration", d.to_string());
    }
    let mut best: Option<Value> = req.call().ok().and_then(|mut r| r.body_mut().read_json().ok());
    if best.as_ref().is_none_or(|v| v.get("plainLyrics").is_none_or(Value::is_null)) {
        let list = get_json("https://lrclib.net/api/search", &[("q", format!("{} {}", t.artist, title).trim().to_string())]);
        if let Some(arr) = list.as_ref().and_then(Value::as_array) {
            let near = |v: &&Value| match (t.duration_secs, v.get("duration").and_then(Value::as_f64)) {
                (Some(d), Some(x)) => (d as f64 - x).abs() < 8.0,
                _ => true,
            };
            best = arr
                .iter()
                .filter(near)
                .find(|v| v.get("syncedLyrics").is_some_and(Value::is_string))
                .or_else(|| arr.iter().filter(near).find(|v| v.get("plainLyrics").is_some_and(Value::is_string)))
                .cloned();
        }
    }
    let v = best?;
    if let Some(s) = v.get("syncedLyrics").and_then(Value::as_str) {
        if let Some(l) = synced(parse_lrc(s), "LRCLIB") {
            return Some(l);
        }
    }
    v.get("plainLyrics").and_then(Value::as_str).map(|p| plain(p, "LRCLIB"))
}

fn simpmusic(t: &Track) -> Option<Lyrics> {
    let v = get_json(&format!("https://api-lyrics.simpmusic.org/v1/{}", t.id), &[])?;
    if v.get("type").and_then(Value::as_str) != Some("success") {
        return None;
    }
    let mut tracks: Vec<&Value> = v.get("data")?.as_array()?.iter().collect();
    if let Some(d) = t.duration_secs {
        tracks.retain(|x| (x.get("durationSeconds").and_then(Value::as_i64).unwrap_or(d as i64) - d as i64).abs() <= 10);
    }
    let best = tracks.first()?;
    for key in ["richSyncLyrics", "syncedLyrics", "plainLyric"] {
        if let Some(text) = best.get(key).and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
            return Some(any_text(text, "SimpMusic"));
        }
    }
    None
}

fn netease(t: &Track) -> Option<Lyrics> {
    let title = clean_title(&t.title);
    let lead = t.artist.split([',', '&']).next().unwrap_or("").trim().to_string();
    let v = get_json(
        "https://music.163.com/api/search/get",
        &[("s", format!("{title} {lead}")), ("type", "1".into()), ("limit", "10".into())],
    )?;
    let songs = v.pointer("/result/songs")?.as_array()?;
    let want = normalize(&title);
    let id = songs
        .iter()
        .filter(|s| {
            let d = s.get("duration").and_then(Value::as_i64).unwrap_or(0) / 1000;
            t.duration_secs.is_none_or(|x| (x as i64 - d).abs() <= 6)
        })
        .find(|s| {
            let name = normalize(s.get("name").and_then(Value::as_str).unwrap_or(""));
            !name.is_empty() && (name.contains(&want) || want.contains(&name))
        })?
        .get("id")?
        .as_i64()?;
    let l = get_json("https://music.163.com/api/song/lyric", &[("id", id.to_string()), ("lv", "1".into())])?;
    let lrc = l.pointer("/lrc/lyric").and_then(Value::as_str)?;
    // NetEase puts credit lines ("作词 : …") at the top.
    let lines: Vec<Line> = parse_lrc(lrc)
        .into_iter()
        .filter(|l| !(l.text.contains(" : ") || l.text.contains('：') || l.text.contains("作词") || l.text.contains("作曲")))
        .collect();
    synced(lines, "NetEase")
}

// ---------- parsing ----------

fn synced(lines: Vec<Line>, source: &'static str) -> Option<Lyrics> {
    (lines.iter().filter(|l| !l.text.trim().is_empty()).count() >= 2).then_some(Lyrics::Synced { lines, source })
}

fn plain(text: &str, source: &'static str) -> Lyrics {
    Lyrics::Plain { lines: text.lines().map(|l| l.trim_end().to_string()).collect(), source }
}

/// LRC (with or without word timing), TTML, or plain text.
fn any_text(text: &str, source: &'static str) -> Lyrics {
    if text.trim_start().starts_with("<tt") || text.contains("<p begin") {
        if let Some(l) = synced(parse_ttml(text), source) {
            return l;
        }
    }
    if let Some(l) = synced(parse_lrc(text), source) {
        return l;
    }
    plain(text, source)
}

/// "Song (Official Video) [4K]" -> "Song"
pub fn clean_title(t: &str) -> String {
    let mut s = t.to_string();
    for (open, close) in [('(', ')'), ('[', ']')] {
        while let (Some(a), Some(b)) = (s.find(open), s.find(close)) {
            if b > a {
                s.replace_range(a..=b, "");
            } else {
                break;
            }
        }
    }
    let s = s.split(" | ").next().unwrap_or(&s).to_string();
    let s = s.split(" - ").last().filter(|_| t.contains(" - ") && !t.starts_with('-')).unwrap_or(&s).to_string();
    s.trim().to_string()
}

fn normalize(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// "mm:ss.xx", "hh:mm:ss.xxx", "12.3s", "1234ms", "12.3"
pub fn parse_time(s: &str) -> Option<Duration> {
    let s = s.trim();
    if let Some(ms) = s.strip_suffix("ms") {
        return ms.parse::<f64>().ok().map(|v| Duration::from_secs_f64(v.max(0.0) / 1000.0));
    }
    if let Some(sec) = s.strip_suffix('s') {
        return sec.parse::<f64>().ok().map(|v| Duration::from_secs_f64(v.max(0.0)));
    }
    let mut total = 0.0f64;
    for part in s.split(':') {
        total = total * 60.0 + part.parse::<f64>().ok()?;
    }
    (total >= 0.0).then(|| Duration::from_secs_f64(total))
}

/// LRC, including "enhanced" word tags: `[00:12.30]<00:12.30>Hello <00:12.80>world`
pub fn parse_lrc(s: &str) -> Vec<Line> {
    let mut out = Vec::new();
    for raw in s.lines() {
        let mut rest = raw.trim();
        let mut stamps = Vec::new();
        while let Some(stripped) = rest.strip_prefix('[') {
            let Some(end) = stripped.find(']') else { break };
            if let Some(t) = parse_time(&stripped[..end]).filter(|_| stripped[..end].contains(':')) {
                stamps.push(t);
            }
            rest = stripped[end + 1..].trim_start();
        }
        if stamps.is_empty() {
            continue;
        }
        // word tags
        let mut words = Vec::new();
        let mut text = String::new();
        if rest.contains('<') {
            let mut cur: Option<(Duration, String)> = None;
            let mut s = rest;
            while !s.is_empty() {
                if let Some(after) = s.strip_prefix('<') {
                    if let Some(end) = after.find('>') {
                        if let Some(t) = parse_time(&after[..end]) {
                            if let Some((st, w)) = cur.take() {
                                if !w.is_empty() {
                                    words.push(Word { start: st, end: t, text: w });
                                }
                            }
                            cur = Some((t, String::new()));
                            s = &after[end + 1..];
                            continue;
                        }
                    }
                }
                let ch = s.chars().next().unwrap();
                text.push(ch);
                if let Some((_, w)) = cur.as_mut() {
                    w.push(ch);
                }
                s = &s[ch.len_utf8()..];
            }
            if let Some((st, w)) = cur {
                if !w.trim().is_empty() {
                    words.push(Word { start: st, end: st + Duration::from_millis(400), text: w });
                }
            }
        } else {
            text = rest.to_string();
        }
        let text = text.trim().to_string();
        for st in stamps {
            out.push(Line { start: st, end: None, text: text.clone(), words: words.clone() });
        }
    }
    out.sort_by_key(|l| l.start);
    fill_ends(&mut out);
    out
}

fn fill_ends(lines: &mut [Line]) {
    for i in 0..lines.len() {
        if lines[i].end.is_none() {
            lines[i].end = lines.get(i + 1).map(|n| n.start);
        }
    }
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';').filter(|e| *e < 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..end];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            e if e.starts_with("#x") => u32::from_str_radix(&e[2..], 16).ok().and_then(char::from_u32),
            e if e.starts_with('#') => e[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => out.push(c),
            None => out.push_str(&rest[..=end]),
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut search = tag;
    while let Some(i) = search.find(name) {
        let before_ok = i == 0 || search.as_bytes()[i - 1].is_ascii_whitespace();
        let after = &search[i + name.len()..];
        if before_ok {
            if let Some(after) = after.trim_start().strip_prefix('=') {
                let after = after.trim_start();
                let q = after.chars().next()?;
                if q == '"' || q == '\'' {
                    let val = &after[1..];
                    return val.find(q).map(|e| &val[..e]);
                }
            }
        }
        search = &search[i + name.len()..];
    }
    None
}

/// Apple-style TTML: `<p begin end>` lines with `<span begin end>` words.
/// Background vocals (`ttm:role="x-bg"`) are kept, in parentheses.
pub fn parse_ttml(s: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut rest = s;
    while let Some(p0) = rest.find("<p") {
        let after = &rest[p0..];
        let Some(tag_end) = after.find('>') else { break };
        let tag = &after[..tag_end];
        if !(tag.starts_with("<p ") || tag.starts_with("<p>")) {
            rest = &after[2..];
            continue;
        }
        let Some(close) = after.find("</p>") else { break };
        let inner = &after[tag_end + 1..close];
        let start = attr(tag, "begin").and_then(parse_time);
        let end = attr(tag, "end").and_then(parse_time);
        rest = &after[close + 4..];
        let Some(start) = start else { continue };

        // walk the spans
        let mut words: Vec<Word> = Vec::new();
        let mut text = String::new();
        let mut depth_bg = 0usize;
        let mut cur: Option<(Duration, Duration)> = None;
        let mut i = inner;
        let mut bg_stack: Vec<bool> = Vec::new();
        while !i.is_empty() {
            if let Some(t) = i.strip_prefix('<') {
                let Some(e) = t.find('>') else { break };
                let tag = &t[..e];
                if tag.starts_with("/span") {
                    if bg_stack.pop() == Some(true) {
                        depth_bg = depth_bg.saturating_sub(1);
                        text.push(')');
                        if let Some(w) = words.last_mut() {
                            w.text.push(')');
                        }
                    }
                    cur = None;
                } else if tag.starts_with("span") {
                    let bg = attr(tag, "ttm:role").is_some_and(|r| r == "x-bg");
                    bg_stack.push(bg);
                    if bg {
                        depth_bg += 1;
                        text.push_str(" (");
                    }
                    let b = attr(tag, "begin").and_then(parse_time);
                    let en = attr(tag, "end").and_then(parse_time);
                    cur = b.map(|b| (b, en.unwrap_or(b + Duration::from_millis(300))));
                } else if tag.starts_with("br") {
                    text.push(' ');
                }
                i = &t[e + 1..];
                continue;
            }
            let next = i.find('<').unwrap_or(i.len());
            let chunk = unescape(&i[..next]);
            i = &i[next..];
            if chunk.trim().is_empty() {
                // a space between word spans belongs to the previous word
                if !chunk.is_empty() {
                    if let Some(w) = words.last_mut() {
                        if !w.text.ends_with(' ') {
                            w.text.push(' ');
                        }
                    }
                    if !text.ends_with(' ') {
                        text.push(' ');
                    }
                }
                continue;
            }
            text.push_str(&chunk);
            if let Some((b, e)) = cur {
                let mut t = chunk.clone();
                if depth_bg > 0 && words.last().is_none_or(|w| !w.text.ends_with('(')) && text.ends_with(&format!("({chunk}")) {
                    t = format!("({chunk}");
                }
                words.push(Word { start: b, end: e, text: t });
            }
        }
        let clean = text.split_whitespace().collect::<Vec<_>>().join(" ").replace("( ", "(");
        if clean.is_empty() {
            continue;
        }
        lines.push(Line { start, end, text: clean, words });
    }
    lines.sort_by_key(|l| l.start);
    fill_ends(&mut lines);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lrc_lines_and_words() {
        let l = parse_lrc("[00:01.50] hello\n[01:02.00]world\nnot a line\n[00:03.00]<00:03.00>one <00:03.50>two");
        assert_eq!(l.len(), 3);
        assert_eq!(l[0].text, "hello");
        assert_eq!(l[0].end, Some(Duration::from_secs(3)));
        assert_eq!(l[1].text, "one two");
        assert_eq!(l[1].words.len(), 2);
        assert_eq!(l[1].words[1].start, Duration::from_millis(3500));
        assert_eq!(l[2].start, Duration::from_secs(62));
    }

    #[test]
    fn parses_ttml_words() {
        let t = r#"<tt><body><div>
            <p begin="00:01.000" end="00:03.000"><span begin="00:01.000" end="00:01.500">Hel</span><span begin="00:01.500" end="00:02.000">lo</span> <span begin="00:02.000" end="00:03.000">there&apos;s</span></p>
            <p begin="4.5s" end="6s"><span begin="4.5s" end="5s">Two</span> <span ttm:role="x-bg"><span begin="5s" end="6s">ooh</span></span></p>
        </div></body></tt>"#;
        let l = parse_ttml(t);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].text, "Hello there's");
        assert_eq!(l[0].words.len(), 3);
        assert_eq!(l[0].words[0].text, "Hel");
        assert!(l[0].words[1].text.ends_with(' '));
        assert_eq!(l[1].start, Duration::from_millis(4500));
        assert!(l[1].text.contains("(ooh)"), "{}", l[1].text);
    }

    #[test]
    fn titles_and_times() {
        assert_eq!(clean_title("Tum Hi Ho (Official Video) [HD]"), "Tum Hi Ho");
        assert_eq!(clean_title("Radiohead - Creep"), "Creep");
        assert_eq!(parse_time("1:02.5"), Some(Duration::from_millis(62500)));
        assert_eq!(parse_time("00:01:02.000"), Some(Duration::from_secs(62)));
        assert_eq!(parse_time("1500ms"), Some(Duration::from_millis(1500)));
    }
}
