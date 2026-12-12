//! Lyrics from LRCLIB (free, no key). Synced lyrics when available, so the
//! current line can be highlighted.

use std::time::Duration;

use serde_json::Value;

use crate::track::Track;

pub enum Lyrics {
    Synced(Vec<(Duration, String)>),
    Plain(Vec<String>),
    None,
}

pub fn fetch(t: &Track) -> Lyrics {
    let title = clean_title(&t.title);
    let agent = crate::net::agent();

    let mut req = agent
        .get("https://lrclib.net/api/get")
        .query("track_name", &title)
        .query("artist_name", &t.artist);
    if let Some(d) = t.duration_secs {
        req = req.query("duration", d.to_string());
    }
    let mut best: Option<Value> = req.call().ok().and_then(|mut r| r.body_mut().read_json().ok());

    if best.as_ref().map_or(true, |v| v.get("plainLyrics").map_or(true, Value::is_null)) {
        let q = format!("{} {}", t.artist, title);
        let list: Option<Value> = agent
            .get("https://lrclib.net/api/search")
            .query("q", q.trim())
            .call()
            .ok()
            .and_then(|mut r| r.body_mut().read_json().ok());
        if let Some(arr) = list.as_ref().and_then(Value::as_array) {
            best = arr
                .iter()
                .find(|v| v.get("syncedLyrics").is_some_and(|s| s.is_string()))
                .or_else(|| arr.iter().find(|v| v.get("plainLyrics").is_some_and(|s| s.is_string())))
                .cloned();
        }
    }

    let Some(v) = best else { return Lyrics::None };
    if let Some(s) = v.get("syncedLyrics").and_then(Value::as_str) {
        let lines = parse_lrc(s);
        if !lines.is_empty() {
            return Lyrics::Synced(lines);
        }
    }
    if let Some(p) = v.get("plainLyrics").and_then(Value::as_str) {
        return Lyrics::Plain(p.lines().map(str::to_string).collect());
    }
    Lyrics::None
}

/// "Song (Official Video) [4K]" -> "Song"
fn clean_title(t: &str) -> String {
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
    s.split(" | ").next().unwrap_or(&s).trim().to_string()
}

/// "[01:02.34] words" -> (62.34 s, "words")
fn parse_lrc(s: &str) -> Vec<(Duration, String)> {
    let mut out = Vec::new();
    for line in s.lines() {
        let mut rest = line.trim();
        let mut stamps = Vec::new();
        while let Some(stripped) = rest.strip_prefix('[') {
            let Some(end) = stripped.find(']') else { break };
            let tag = &stripped[..end];
            if let Some((m, sec)) = tag.split_once(':') {
                if let (Ok(m), Ok(sec)) = (m.parse::<u64>(), sec.parse::<f64>()) {
                    stamps.push(Duration::from_secs_f64(m as f64 * 60.0 + sec));
                }
            }
            rest = stripped[end + 1..].trim_start();
        }
        for st in stamps {
            out.push((st, rest.to_string()));
        }
    }
    out.sort_by_key(|(d, _)| *d);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lrc_and_titles() {
        let l = parse_lrc("[00:01.50] hello\n[01:02.00]world\nnot a line");
        assert_eq!(l.len(), 2);
        assert_eq!(l[1].0, Duration::from_secs(62));
        assert_eq!(l[0].1, "hello");
        assert_eq!(clean_title("Tum Hi Ho (Official Video) [HD]"), "Tum Hi Ho");
    }
}
