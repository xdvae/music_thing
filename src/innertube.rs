//! Instant stream links straight from YouTube, the way Mochy does it.
//!
//! Mochy uses NewPipeExtractor, which asks YouTube for a song's streams as
//! the Android YouTube app (through the `reel/reel_item_watch` endpoint).
//! That client gets direct audio links back that need no signature
//! deciphering and no JavaScript, so one small HTTP request (a few hundred
//! milliseconds) is enough to start playing. yt-dlp is only the fallback
//! (and what the download button uses).
//!
//! Recipe and client values follow NewPipeExtractor v0.25.2 (Jan 2026).

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::resolve::Resolved;

const GAPIS: &str = "https://youtubei.googleapis.com/youtubei/v1/";
const CLIENT_NAME: &str = "ANDROID";
const CLIENT_VERSION: &str = "21.03.36";
const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn user_agent() -> String {
    format!("com.google.android.youtube/{CLIENT_VERSION} (Linux; U; Android 15; US) gzip")
}

fn random_string(n: usize) -> String {
    (0..n).map(|_| ALPHABET[fastrand::usize(..ALPHABET.len())] as char).collect()
}

fn context(visitor: Option<&str>) -> Value {
    let mut client = json!({
        "clientName": CLIENT_NAME,
        "clientVersion": CLIENT_VERSION,
        "clientScreen": "WATCH",
        "platform": "MOBILE",
        "osName": "Android",
        "osVersion": "16",
        "androidSdkVersion": 36,
        "hl": "en",
        "gl": "US",
        "utcOffsetMinutes": 0
    });
    if let Some(v) = visitor {
        client["visitorData"] = json!(v);
    }
    json!({
        "client": client,
        "request": { "internalExperimentFlags": [], "useSsl": true },
        "user": { "lockedSafetyMode": false }
    })
}

fn post(url: &str, body: &Value) -> Result<Value, String> {
    let mut resp = crate::net::agent()
        .post(url)
        .header("User-Agent", &user_agent())
        .header("X-Goog-Api-Format-Version", "2")
        .header("Content-Type", "application/json")
        .send_json(body)
        .map_err(|e| e.to_string())?;
    resp.body_mut()
        .with_config()
        .limit(16 * 1024 * 1024)
        .read_json()
        .map_err(|e| e.to_string())
}

/// YouTube wants a visitor id with every player request. One is good for
/// hours, so it's fetched once and reused.
fn visitor_data() -> Result<String, String> {
    static CACHE: OnceLock<Mutex<Option<(String, Instant)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    if let Some((v, at)) = cache.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        if at.elapsed() < Duration::from_secs(3 * 3600) {
            return Ok(v.clone());
        }
    }
    let v = post(&format!("{GAPIS}visitor_id?prettyPrint=false"), &json!({ "context": context(None) }))?;
    let vd = v
        .pointer("/responseContext/visitorData")
        .and_then(Value::as_str)
        .ok_or("no visitorData")?
        .to_string();
    *cache.lock().unwrap_or_else(|e| e.into_inner()) = Some((vd.clone(), Instant::now()));
    Ok(vd)
}

/// Direct audio link for a song. `data_saver` prefers the small AAC stream.
pub fn resolve(video_id: &str, data_saver: bool) -> Result<Resolved, String> {
    let visitor = visitor_data()?;
    let cpn = random_string(16);
    let body = json!({
        "context": context(Some(&visitor)),
        "playerRequest": {
            "videoId": video_id,
            "cpn": cpn,
            "contentCheckOk": true,
            "racyCheckOk": true
        },
        "disablePlayerResponse": false
    });
    let url = format!(
        "{GAPIS}reel/reel_item_watch?prettyPrint=false&t={}&id={video_id}&$fields=playerResponse",
        random_string(12)
    );
    let v = post(&url, &body)?;
    let player = v.get("playerResponse").unwrap_or(&v);
    pick_audio(player, &cpn, data_saver)
}

/// Choose the AAC (.m4a) audio stream from a player response.
fn pick_audio(player: &Value, cpn: &str, data_saver: bool) -> Result<Resolved, String> {
    let status = player.pointer("/playabilityStatus/status").and_then(Value::as_str).unwrap_or("");
    if status != "OK" {
        let reason = player
            .pointer("/playabilityStatus/reason")
            .and_then(Value::as_str)
            .unwrap_or(if status.is_empty() { "no player response" } else { status });
        return Err(format!("YouTube: {reason}"));
    }
    let formats = player
        .pointer("/streamingData/adaptiveFormats")
        .and_then(Value::as_array)
        .ok_or("no streams")?;
    // AAC audio with a direct URL (no cipher).
    let mut aac: Vec<&Value> = formats
        .iter()
        .filter(|f| {
            f.get("mimeType").and_then(Value::as_str).is_some_and(|m| m.starts_with("audio/mp4"))
                && f.get("url").and_then(Value::as_str).is_some()
        })
        .collect();
    if aac.is_empty() {
        return Err("no direct AAC stream".into());
    }
    let bitrate = |f: &&Value| f.get("bitrate").and_then(Value::as_u64).unwrap_or(0);
    aac.sort_by_key(bitrate);
    // Skip dubbed / descriptive tracks when there's an original one.
    let original: Vec<&Value> = aac
        .iter()
        .copied()
        .filter(|f| f.pointer("/audioTrack/audioIsDefault").and_then(Value::as_bool).unwrap_or(true))
        .collect();
    let pool = if original.is_empty() { &aac } else { &original };
    let f = if data_saver { pool.first() } else { pool.last() }.ok_or("no stream")?;

    let mut url = f.get("url").and_then(Value::as_str).unwrap_or_default().to_string();
    url.push_str("&cpn=");
    url.push_str(cpn);
    let size = f.get("contentLength").and_then(Value::as_str).and_then(|s| s.parse::<u64>().ok());
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let expires = url
        .split(['?', '&'])
        .find_map(|kv| kv.strip_prefix("expire="))
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(now + 5 * 3600);
    Ok(Resolved { url, headers: vec![("User-Agent".into(), user_agent())], size, expires })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_best_original_aac() {
        let p = json!({
            "playabilityStatus": { "status": "OK" },
            "streamingData": { "adaptiveFormats": [
                { "itag": 251, "mimeType": "audio/webm; codecs=\"opus\"", "bitrate": 140000, "url": "https://x/opus" },
                { "itag": 139, "mimeType": "audio/mp4; codecs=\"mp4a.40.5\"", "bitrate": 50000, "url": "https://x/139?expire=4102444800", "contentLength": "1200000" },
                { "itag": 140, "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "bitrate": 130000, "url": "https://x/140?expire=4102444800", "contentLength": "3400000" },
                { "itag": 140, "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "bitrate": 131000, "url": "https://x/dub", "audioTrack": { "audioIsDefault": false } },
                { "itag": 18, "mimeType": "video/mp4", "bitrate": 500000, "url": "https://x/video" }
            ]}
        });
        let r = pick_audio(&p, "CPN", false).unwrap();
        assert!(r.url.starts_with("https://x/140") && r.url.ends_with("&cpn=CPN"));
        assert_eq!(r.size, Some(3_400_000));
        assert_eq!(r.expires, 4102444800);
        let small = pick_audio(&p, "CPN", true).unwrap();
        assert!(small.url.starts_with("https://x/139"));
        let bad = json!({ "playabilityStatus": { "status": "LOGIN_REQUIRED", "reason": "Sign in" } });
        assert_eq!(pick_audio(&bad, "c", false).unwrap_err(), "YouTube: Sign in");
    }
}
