//! YouTube Music search over InnerTube — the same private JSON API the
//! music.youtube.com web app (and Mochy, via its InnerTube module) uses.
//!
//! It gives proper song results: title, artist, album, duration. The
//! response layout changes now and then, so instead of hard-coding one
//! path we walk the whole tree and pick up every song row we find.

use std::time::Duration;

use serde_json::{Value, json};

use crate::track::{Track, parse_clock};

const URL: &str = "https://music.youtube.com/youtubei/v1/search?prettyPrint=false";
const CLIENT_VERSION: &str = "1.20260707.12.00";
/// "Songs" filter for YT Music search (same value yt-dlp uses).
const SONGS_PARAMS: &str = "EgWKAQIIAWoKEAoQAxAEEAkQBQ==";

pub fn search(query: &str) -> Result<Vec<Track>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .into();

    let body = json!({
        "context": { "client": {
            "clientName": "WEB_REMIX",
            "clientVersion": CLIENT_VERSION,
            "hl": "en",
            "gl": "US"
        }},
        "query": query,
        "params": SONGS_PARAMS,
    });

    let mut resp = agent
        .post(URL)
        .header("Content-Type", "application/json")
        .header("Origin", "https://music.youtube.com")
        .header("Referer", "https://music.youtube.com/")
        .header("X-Youtube-Client-Name", "67")
        .header("X-Youtube-Client-Version", CLIENT_VERSION)
        .header(
            "User-Agent",
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36",
        )
        .send_json(&body)
        .map_err(|e| format!("YT Music request failed: {e}"))?;

    let v: Value = resp
        .body_mut()
        .with_config()
        .limit(32 * 1024 * 1024)
        .read_json()
        .map_err(|e| format!("YT Music bad response: {e}"))?;

    Ok(parse(&v))
}

/// Pull song rows out of a search response.
pub fn parse(v: &Value) -> Vec<Track> {
    let mut rows = Vec::new();
    collect(v, "musicResponsiveListItemRenderer", &mut rows);

    let mut out: Vec<Track> = Vec::new();
    for r in rows {
        if let Some(t) = row_to_track(r) {
            if !out.iter().any(|o| o.id == t.id) {
                out.push(t);
            }
        }
    }
    out
}

fn collect<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(map) => {
            for (k, child) in map {
                if k == key {
                    out.push(child);
                } else {
                    collect(child, key, out);
                }
            }
        }
        Value::Array(arr) => arr.iter().for_each(|c| collect(c, key, out)),
        _ => {}
    }
}

fn runs_text(v: Option<&Value>) -> Vec<String> {
    v.and_then(|t| t.get("runs"))
        .and_then(Value::as_array)
        .map(|runs| {
            runs.iter()
                .filter_map(|r| r.get("text").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn flex_column(r: &Value, i: usize) -> Option<&Value> {
    r.get("flexColumns")?
        .get(i)?
        .get("musicResponsiveListItemFlexColumnRenderer")?
        .get("text")
}

fn row_to_track(r: &Value) -> Option<Track> {
    let id = r
        .pointer("/playlistItemData/videoId")
        .or_else(|| {
            r.pointer(
                "/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId",
            )
        })
        .and_then(Value::as_str)?
        .to_string();

    let title = runs_text(flex_column(r, 0)).concat();
    if title.is_empty() {
        return None;
    }

    // Second column looks like: "Artist • Album • 3:45"
    // (unfiltered searches prefix it with "Song • ").
    let subtitle = runs_text(flex_column(r, 1)).concat();
    let mut parts: Vec<String> = subtitle
        .split(" • ")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if matches!(parts.first().map(String::as_str), Some("Song" | "Video" | "Episode")) {
        parts.remove(0);
    }

    let mut duration_secs = r
        .pointer("/fixedColumns/0/musicResponsiveListItemFixedColumnRenderer/text")
        .map(|t| runs_text(Some(t)).concat())
        .and_then(|s| parse_clock(&s));
    if let Some(last) = parts.last() {
        if let Some(d) = parse_clock(last) {
            duration_secs = duration_secs.or(Some(d));
            parts.pop();
        }
    }
    // Drop play/view counts like "1.2B plays".
    parts.retain(|p| !p.ends_with(" plays") && !p.ends_with(" views"));

    let artist = parts.first().cloned().unwrap_or_default();
    let album = parts.get(1).cloned();

    let thumbnail = r
        .pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails")
        .and_then(Value::as_array)
        .and_then(|a| a.last())
        .and_then(|t| t.get("url"))
        .and_then(Value::as_str)
        .map(str::to_string);

    Some(Track { id, title, artist, album, duration_secs, thumbnail })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, title: &str, sub: &[&str]) -> Value {
        let runs: Vec<Value> = sub.iter().map(|t| json!({ "text": t })).collect();
        json!({ "musicResponsiveListItemRenderer": {
            "playlistItemData": { "videoId": id },
            "flexColumns": [
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": title }] } } },
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": runs } } }
            ]
        }})
    }

    #[test]
    fn parses_nested_song_rows() {
        let v = json!({ "contents": { "tabbedSearchResultsRenderer": { "tabs": [ { "tabRenderer": { "content": {
            "sectionListRenderer": { "contents": [ { "musicShelfRenderer": { "contents": [
                row("aaaaaaaaaaa", "Song One", &["Artist A", " • ", "Album X", " • ", "3:45"]),
                row("bbbbbbbbbbb", "Song Two", &["Song", " • ", "Artist B", " & ", "C", " • ", "4:01"]),
                row("aaaaaaaaaaa", "dupe", &["x"]),
            ]}}]}
        }}}]}}});
        let t = parse(&v);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].title, "Song One");
        assert_eq!(t[0].artist, "Artist A");
        assert_eq!(t[0].album.as_deref(), Some("Album X"));
        assert_eq!(t[0].duration_secs, Some(225));
        assert_eq!(t[1].artist, "Artist B & C");
        assert_eq!(t[1].album, None);
        assert_eq!(t[1].duration_secs, Some(241));
    }

    #[test]
    fn skips_rows_without_video() {
        let v = json!({ "musicResponsiveListItemRenderer": {
            "flexColumns": [ { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "An Artist" }] } } } ]
        }});
        assert!(parse(&v).is_empty());
    }
}
