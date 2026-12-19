//! YouTube Music over InnerTube — the same private JSON API the
//! music.youtube.com web app (and Mochy, via its InnerTube module) uses.
//!
//! The response layout changes now and then, so instead of hard-coding one
//! path we walk the whole tree and pick up every row we recognise.

use serde_json::{Value, json};

use crate::track::{Album, Track, parse_clock};

const BASE: &str = "https://music.youtube.com/youtubei/v1";
const CLIENT_VERSION: &str = "1.20260707.12.00";
/// Search filters (same values yt-dlp uses).
const SONGS_PARAMS: &str = "EgWKAQIIAWoKEAoQAxAEEAkQBQ==";
const ALBUMS_PARAMS: &str = "EgWKAQIYAWoKEAoQAxAEEAkQBQ==";

fn call(endpoint: &str, mut body: Value) -> Result<Value, String> {
    body["context"] = json!({ "client": {
        "clientName": "WEB_REMIX",
        "clientVersion": CLIENT_VERSION,
        "hl": "en",
        "gl": "US"
    }});
    let mut resp = crate::net::agent()
        .post(&format!("{BASE}/{endpoint}?prettyPrint=false"))
        .header("Content-Type", "application/json")
        .header("Origin", "https://music.youtube.com")
        .header("Referer", "https://music.youtube.com/")
        .header("X-Youtube-Client-Name", "67")
        .header("X-Youtube-Client-Version", CLIENT_VERSION)
        .send_json(&body)
        .map_err(|e| format!("YT Music request failed: {e}"))?;
    resp.body_mut()
        .with_config()
        .limit(32 * 1024 * 1024)
        .read_json()
        .map_err(|e| format!("YT Music bad response: {e}"))
}

pub fn search(query: &str) -> Result<Vec<Track>, String> {
    let v = call("search", json!({ "query": query, "params": SONGS_PARAMS }))?;
    Ok(parse(&v))
}

pub fn search_albums(query: &str) -> Result<Vec<Album>, String> {
    let v = call("search", json!({ "query": query, "params": ALBUMS_PARAMS }))?;
    Ok(parse_albums(&v))
}

/// An album page: (album info, its songs).
pub fn album(browse_id: &str) -> Result<(Album, Vec<Track>), String> {
    let v = call("browse", json!({ "browseId": browse_id }))?;
    let (album, tracks) = parse_album_page(&v, browse_id);
    if tracks.is_empty() {
        return Err("album has no playable songs".into());
    }
    Ok((album, tracks))
}

/// What YouTube Music suggests while you type: text completions plus a few
/// songs (artists and albums come back as rows without a video id).
pub fn suggestions(input: &str) -> Result<(Vec<String>, Vec<Track>, Vec<Album>), String> {
    let v = call("music/get_search_suggestions", json!({ "input": input }))?;
    let mut texts = Vec::new();
    let mut sugg = Vec::new();
    collect(&v, "searchSuggestionRenderer", &mut sugg);
    for s in sugg {
        let t = runs_text(s.get("suggestion")).concat();
        if !t.is_empty() && !texts.contains(&t) {
            texts.push(t);
        }
    }
    Ok((texts, parse(&v), parse_albums(&v)))
}

/// YouTube Music's own lyrics (plain text) for a song.
pub fn lyrics(video_id: &str) -> Option<String> {
    let v = call("next", json!({ "videoId": video_id, "isAudioOnly": true })).ok()?;
    let mut tabs = Vec::new();
    collect(&v, "tabRenderer", &mut tabs);
    let browse_id = tabs.iter().find_map(|t| {
        t.pointer("/endpoint/browseEndpoint/browseId").and_then(Value::as_str).filter(|id| id.starts_with("MPLY"))
    })?;
    let page = call("browse", json!({ "browseId": browse_id })).ok()?;
    let mut shelves = Vec::new();
    collect(&page, "musicDescriptionShelfRenderer", &mut shelves);
    let text = runs_text(shelves.first()?.get("description")).concat();
    (!text.trim().is_empty()).then_some(text)
}

/// "Song radio": songs YouTube Music thinks go with this one — the same list
/// its own app plays after a song. Used for recommendations and autoplay.
pub fn radio(video_id: &str) -> Result<Vec<Track>, String> {
    let v = call(
        "next",
        json!({
            "videoId": video_id,
            "playlistId": format!("RDAMVM{video_id}"),
            "isAudioOnly": true,
            "params": "wAEB"
        }),
    )?;
    Ok(parse_radio(&v, video_id))
}

fn parse_radio(v: &Value, video_id: &str) -> Vec<Track> {
    let mut rows = Vec::new();
    collect(v, "playlistPanelVideoRenderer", &mut rows);
    let mut out: Vec<Track> = Vec::new();
    for r in rows {
        let Some(id) = r.get("videoId").and_then(Value::as_str) else { continue };
        if id == video_id || out.iter().any(|t| t.id == id) {
            continue;
        }
        let title = runs_text(r.get("title")).concat();
        // "Artist • Album • 2011"
        let byline = runs(r.get("longBylineText"));
        let parts = split_dots(&runs_text(r.get("longBylineText")).concat());
        let album_id = byline
            .iter()
            .filter_map(|run| run.pointer("/navigationEndpoint/browseEndpoint/browseId").and_then(Value::as_str))
            .find(|id| id.starts_with("MPRE"))
            .map(str::to_string);
        let artist = parts.first().cloned().unwrap_or_default();
        let album = if album_id.is_some() { parts.get(1).cloned() } else { None };
        let duration_secs = parse_clock(&runs_text(r.get("lengthText")).concat());
        let thumbnail = r
            .pointer("/thumbnail/thumbnails")
            .and_then(Value::as_array)
            .and_then(|a| a.last())
            .and_then(|t| t.get("url"))
            .and_then(Value::as_str)
            .map(str::to_string);
        if title.is_empty() {
            continue;
        }
        out.push(Track { id: id.to_string(), title, artist, album, duration_secs, thumbnail, album_id });
    }
    out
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

pub fn parse_albums(v: &Value) -> Vec<Album> {
    let mut rows = Vec::new();
    collect(v, "musicResponsiveListItemRenderer", &mut rows);
    let mut out: Vec<Album> = Vec::new();
    for r in rows {
        let Some(id) = r
            .pointer("/navigationEndpoint/browseEndpoint/browseId")
            .and_then(Value::as_str)
            .filter(|id| id.starts_with("MPRE"))
        else {
            continue;
        };
        let title = runs_text(flex_column(r, 0)).concat();
        // "Album • Radiohead • 1997"
        let parts = split_dots(&runs_text(flex_column(r, 1)).concat());
        let (kind, rest) = match parts.first().map(String::as_str) {
            Some(k @ ("Album" | "EP" | "Single")) => (k.to_string(), &parts[1..]),
            _ => ("Album".to_string(), &parts[..]),
        };
        let year = rest
            .last()
            .filter(|y| y.len() == 4 && y.chars().all(|c| c.is_ascii_digit()))
            .cloned()
            .unwrap_or_default();
        let artist = rest.first().filter(|a| **a != year).cloned().unwrap_or_default();
        if title.is_empty() || out.iter().any(|a| a.browse_id == id) {
            continue;
        }
        out.push(Album { browse_id: id.to_string(), title, artist, kind, year, thumbnail: thumb(r) });
    }
    out
}

fn parse_album_page(v: &Value, browse_id: &str) -> (Album, Vec<Track>) {
    // Header: newer layout is musicResponsiveHeaderRenderer, older musicDetailHeaderRenderer.
    let mut headers = Vec::new();
    collect(v, "musicResponsiveHeaderRenderer", &mut headers);
    collect(v, "musicDetailHeaderRenderer", &mut headers);
    let h = headers.first().copied();

    let title = h.map(|h| runs_text(h.get("title")).concat()).unwrap_or_default();
    let mut artist = h.map(|h| runs_text(h.get("straplineTextOne")).concat()).unwrap_or_default();
    let subtitle = h.map(|h| split_dots(&runs_text(h.get("subtitle")).concat())).unwrap_or_default();
    if artist.is_empty() {
        // old header: "Album • Artist • 1997"
        artist = subtitle.get(1).cloned().unwrap_or_default();
    }
    let year = subtitle
        .iter()
        .find(|y| y.len() == 4 && y.chars().all(|c| c.is_ascii_digit()))
        .cloned()
        .unwrap_or_default();
    let kind = subtitle.first().cloned().unwrap_or_else(|| "Album".into());
    let thumbnail = h.and_then(|h| {
        let mut th = Vec::new();
        collect(h, "thumbnails", &mut th);
        th.first()
            .and_then(|a| a.as_array())
            .and_then(|a| a.last())
            .and_then(|t| t.get("url"))
            .and_then(Value::as_str)
            .map(str::to_string)
    });

    let mut tracks = parse(v);
    for t in &mut tracks {
        if t.artist.is_empty() {
            t.artist = artist.clone();
        }
        if t.album.is_none() && !title.is_empty() {
            t.album = Some(title.clone());
        }
        t.album_id = Some(browse_id.to_string());
        if t.thumbnail.is_none() {
            t.thumbnail = thumbnail.clone();
        }
    }
    (Album { browse_id: browse_id.to_string(), title, artist, kind, year, thumbnail }, tracks)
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

fn runs(v: Option<&Value>) -> Vec<&Value> {
    v.and_then(|t| t.get("runs"))
        .and_then(Value::as_array)
        .map(|r| r.iter().collect())
        .unwrap_or_default()
}

fn runs_text(v: Option<&Value>) -> Vec<String> {
    runs(v)
        .iter()
        .filter_map(|r| r.get("text").and_then(Value::as_str))
        .map(str::to_string)
        .collect()
}

fn split_dots(s: &str) -> Vec<String> {
    s.split(" • ").map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect()
}

fn flex_column(r: &Value, i: usize) -> Option<&Value> {
    r.get("flexColumns")?
        .get(i)?
        .get("musicResponsiveListItemFlexColumnRenderer")?
        .get("text")
}

fn thumb(r: &Value) -> Option<String> {
    r.pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails")
        .and_then(Value::as_array)
        .and_then(|a| a.last())
        .and_then(|t| t.get("url"))
        .and_then(Value::as_str)
        .map(str::to_string)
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

    // The album link, if the row has one.
    let album_id = runs(flex_column(r, 1))
        .iter()
        .filter_map(|run| run.pointer("/navigationEndpoint/browseEndpoint/browseId").and_then(Value::as_str))
        .find(|id| id.starts_with("MPRE"))
        .map(str::to_string);

    // Second column looks like: "Artist • Album • 3:45"
    // (unfiltered searches prefix it with "Song • ").
    let mut parts = split_dots(&runs_text(flex_column(r, 1)).concat());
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

    Some(Track { id, title, artist, album, duration_secs, thumbnail: thumb(r), album_id })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, title: &str, sub: &[&str]) -> Value {
        let runs: Vec<Value> = sub
            .iter()
            .map(|t| {
                if *t == "Album X" {
                    json!({ "text": t, "navigationEndpoint": { "browseEndpoint": { "browseId": "MPREb_abc" } } })
                } else {
                    json!({ "text": t })
                }
            })
            .collect();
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
        assert_eq!(t[0].album_id.as_deref(), Some("MPREb_abc"));
        assert_eq!(t[0].duration_secs, Some(225));
        assert_eq!(t[1].artist, "Artist B & C");
        assert_eq!(t[1].album, None);
        assert_eq!(t[1].duration_secs, Some(241));
    }

    #[test]
    fn parses_album_results_and_page() {
        let v = json!({ "x": [ { "musicResponsiveListItemRenderer": {
            "navigationEndpoint": { "browseEndpoint": { "browseId": "MPREb_ok" } },
            "flexColumns": [
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "OK Computer" }] } } },
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Album" }, { "text": " • " }, { "text": "Radiohead" }, { "text": " • " }, { "text": "1997" }] } } }
            ]
        }}]});
        let a = parse_albums(&v);
        assert_eq!(a.len(), 1);
        assert_eq!((a[0].artist.as_str(), a[0].year.as_str(), a[0].kind.as_str()), ("Radiohead", "1997", "Album"));

        let page = json!({
            "header": { "musicResponsiveHeaderRenderer": {
                "title": { "runs": [{ "text": "OK Computer" }] },
                "straplineTextOne": { "runs": [{ "text": "Radiohead" }] },
                "subtitle": { "runs": [{ "text": "Album" }, { "text": " • " }, { "text": "1997" }] }
            }},
            "shelf": [ row("ccccccccccc", "Airbag", &[]) ]
        });
        let (al, tracks) = parse_album_page(&page, "MPREb_ok");
        assert_eq!(al.title, "OK Computer");
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].artist, "Radiohead");
        assert_eq!(tracks[0].album.as_deref(), Some("OK Computer"));
    }

    #[test]
    fn radio_rows() {
        let v = json!({ "contents": [ { "playlistPanelVideoRenderer": {
            "videoId": "rrrrrrrrrrr",
            "title": { "runs": [{ "text": "Karma Police" }] },
            "longBylineText": { "runs": [
                { "text": "Radiohead" }, { "text": " • " },
                { "text": "OK Computer", "navigationEndpoint": { "browseEndpoint": { "browseId": "MPREb_ok" } } },
                { "text": " • " }, { "text": "1997" } ] },
            "lengthText": { "runs": [{ "text": "4:22" }] }
        }}]});
        let t = parse_radio(&v, "seedseedsee");
        assert_eq!(t.len(), 1);
        assert_eq!((t[0].artist.as_str(), t[0].album.as_deref(), t[0].duration_secs), ("Radiohead", Some("OK Computer"), Some(262)));
        assert_eq!(t[0].album_id.as_deref(), Some("MPREb_ok"));
    }

    #[test]
    fn skips_rows_without_video() {
        let v = json!({ "musicResponsiveListItemRenderer": {
            "flexColumns": [ { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "An Artist" }] } } } ]
        }});
        assert!(parse(&v).is_empty());
    }
}
