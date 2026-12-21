//! Instant stream links straight from YouTube.
//!
//! Like Mochy Desktop, tunebox asks YouTube's `player` endpoint for a song as
//! one of YouTube's own apps. These clients get direct audio links back that
//! need no signature deciphering and no JavaScript, so one small HTTP request
//! (a few hundred milliseconds) is enough to start playing. The clients are
//! tried in this order:
//!
//! 1. **visionOS** (the Apple Vision Pro app), with its own visitor id
//! 2. **iPadOS** (the iPad app), with a YouTube Music visitor id
//! 3. **Android VR** (the Meta Quest app)
//! 4. **Android** (`reel/reel_item_watch`, the NewPipe method)
//!
//! A link is only used if it serves the whole song (some links stop after the
//! first megabyte). yt-dlp stays as the last fallback, and is what the
//! download button uses.
//!
//! This is tunebox's own implementation of that approach; client values match
//! what Mochy Desktop and NewPipe use in Dec 2026 / Jan 2026.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::resolve::Resolved;

const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
const WEB_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";

/// One of YouTube's apps, as far as the player request is concerned.
pub struct Client {
    pub name: &'static str,
    version: &'static str,
    id: &'static str,
    user_agent: &'static str,
    os_name: &'static str,
    os_version: &'static str,
    device_make: Option<&'static str>,
    device_model: Option<&'static str>,
    sdk: Option<u32>,
    origin: &'static str,
    format_version: &'static str,
    screen: Option<&'static str>,
    platform: Option<&'static str>,
    /// Ask YouTube for a visitor id made for this client (else use YT Music's).
    own_visitor: bool,
    /// Uses the Android `reel_item_watch` endpoint instead of `player`.
    reel: bool,
}

pub const VISION_OS: Client = Client {
    name: "VISIONOS",
    version: "1.04",
    id: "101",
    user_agent: "com.google.visionos.youtube/1.04(RealityDevice17,1; U; CPU visionOS 26_6_0 like Mac OS X; US)",
    os_name: "visionOS",
    os_version: "26.6.0.23O770",
    device_make: Some("Apple"),
    device_model: Some("RealityDevice17,1"),
    sdk: None,
    origin: "https://www.youtube.com",
    format_version: "2",
    screen: Some("WATCH"),
    platform: Some("MOBILE"),
    own_visitor: true,
    reel: false,
};

pub const IPAD_OS: Client = Client {
    name: "IOS",
    version: "21.03.3",
    id: "5",
    user_agent: "com.google.ios.youtube/21.03.3 (iPad7,6; U; CPU iPadOS 17_7_10 like Mac OS X; en-US)",
    os_name: "iPadOS",
    os_version: "17.7.10.21H450",
    device_make: Some("Apple"),
    device_model: Some("iPad7,6"),
    sdk: None,
    origin: "https://music.youtube.com",
    format_version: "1",
    screen: None,
    platform: None,
    own_visitor: false,
    reel: false,
};

pub const ANDROID: Client = Client {
    name: "ANDROID",
    version: "21.03.36",
    id: "3",
    user_agent: "com.google.android.youtube/21.03.36 (Linux; U; Android 15; US) gzip",
    os_name: "Android",
    os_version: "16",
    device_make: None,
    device_model: None,
    sdk: Some(36),
    origin: "https://youtubei.googleapis.com",
    format_version: "2",
    screen: Some("WATCH"),
    platform: Some("MOBILE"),
    own_visitor: true,
    reel: true,
};

/// The Meta Quest app: also gets plain links with no extra checks (what
/// yt-dlp falls back on). Helps when the Apple clients are refused.
pub const ANDROID_VR: Client = Client {
    name: "ANDROID_VR",
    version: "1.65.10",
    id: "28",
    user_agent: "com.google.android.apps.youtube.vr.oculus/1.65.10 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip",
    os_name: "Android",
    os_version: "12L",
    device_make: Some("Oculus"),
    device_model: Some("Quest 3"),
    sdk: Some(32),
    origin: "https://www.youtube.com",
    format_version: "2",
    screen: None,
    platform: None,
    own_visitor: true,
    reel: false,
};

pub const CLIENTS: [&Client; 4] = [&VISION_OS, &IPAD_OS, &ANDROID_VR, &ANDROID];

fn random_string(n: usize) -> String {
    (0..n).map(|_| ALPHABET[fastrand::usize(..ALPHABET.len())] as char).collect()
}

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Client {
    fn context(&self, visitor: Option<&str>) -> Value {
        let mut c = json!({
            "clientName": self.name,
            "clientVersion": self.version,
            "osName": self.os_name,
            "osVersion": self.os_version,
            "hl": "en",
            "gl": "US",
        });
        if let Some(s) = self.screen {
            c["clientScreen"] = json!(s);
            c["utcOffsetMinutes"] = json!(0);
        }
        if let Some(p) = self.platform {
            c["platform"] = json!(p);
        }
        if let Some(m) = self.device_make {
            c["deviceMake"] = json!(m);
        }
        if let Some(m) = self.device_model {
            c["deviceModel"] = json!(m);
        }
        if let Some(s) = self.sdk {
            c["androidSdkVersion"] = json!(s);
        }
        if let Some(v) = visitor {
            c["visitorData"] = json!(v);
        }
        let mut ctx = json!({ "client": c });
        if self.reel {
            ctx["request"] = json!({ "internalExperimentFlags": [], "useSsl": true });
            ctx["user"] = json!({ "lockedSafetyMode": false });
        }
        ctx
    }

    fn post(&self, endpoint: &str, mut body: Value, visitor: Option<&str>) -> Result<Value, String> {
        body["context"] = self.context(visitor);
        let mut url = format!("{}/youtubei/v1/{endpoint}", self.origin);
        url.push_str(if endpoint.contains('?') { "&prettyPrint=false" } else { "?prettyPrint=false" });
        let mut req = crate::net::agent()
            .post(&url)
            .header("Content-Type", "application/json")
            .header("User-Agent", self.user_agent)
            .header("Accept-Language", "en-US,en;q=0.9")
            .header("X-Goog-Api-Format-Version", self.format_version)
            .header("X-YouTube-Client-Name", self.id)
            .header("X-YouTube-Client-Version", self.version);
        if let Some(v) = visitor {
            req = req.header("X-Goog-Visitor-Id", v);
        }
        let mut resp = req.send_json(&body).map_err(|e| e.to_string())?;
        resp.body_mut().with_config().limit(16 * 1024 * 1024).read_json().map_err(|e| e.to_string())
    }
}

// ---------- visitor ids (good for hours, so cached) ----------

fn visitor_cache() -> &'static Mutex<HashMap<&'static str, (String, Instant)>> {
    static C: OnceLock<Mutex<HashMap<&'static str, (String, Instant)>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

fn visitor_for(client: &Client) -> Option<String> {
    let key = if client.own_visitor { client.name } else { "WEB_REMIX" };
    if let Some((v, at)) = visitor_cache().lock().unwrap_or_else(|e| e.into_inner()).get(key) {
        if at.elapsed() < Duration::from_secs(3 * 3600) {
            return Some(v.clone());
        }
    }
    let v = if client.own_visitor {
        let r = client.post("visitor_id", json!({}), None).ok()?;
        r.pointer("/responseContext/visitorData")?.as_str()?.to_string()
    } else {
        music_visitor()?
    };
    visitor_cache().lock().unwrap_or_else(|e| e.into_inner()).insert(key, (v.clone(), Instant::now()));
    Some(v)
}

/// YouTube Music hands out a visitor id in its service-worker data.
fn music_visitor() -> Option<String> {
    let mut r = crate::net::agent()
        .get("https://music.youtube.com/sw.js_data")
        .header("User-Agent", WEB_UA)
        .call()
        .ok()?;
    let text = r.body_mut().read_to_string().ok()?;
    let v: Value = serde_json::from_str(text.get(5..)?).ok()?;
    v.get(0)?
        .get(2)?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .find(|s| s.starts_with("Cgt") || s.starts_with("Cgs"))
        .map(str::to_string)
}

fn forget_visitor(client: &Client) {
    let key = if client.own_visitor { client.name } else { "WEB_REMIX" };
    visitor_cache().lock().unwrap_or_else(|e| e.into_inner()).remove(key);
}

// ---------- the player request ----------

fn player(client: &Client, video_id: &str) -> Result<(Value, String), String> {
    let visitor = visitor_for(client);
    let cpn = random_string(16);
    let v = if client.reel {
        let body = json!({
            "playerRequest": { "videoId": video_id, "contentCheckOk": true, "racyCheckOk": true },
            "disablePlayerResponse": false
        });
        let ep = format!("reel/reel_item_watch?t={}&id={video_id}&$fields=playerResponse", random_string(12));
        let r = client.post(&ep, body, visitor.as_deref())?;
        r.get("playerResponse").cloned().unwrap_or(r)
    } else {
        client.post(
            "player",
            json!({ "videoId": video_id, "contentCheckOk": true, "racyCheckOk": true }),
            visitor.as_deref(),
        )?
    };
    let status = v.pointer("/playabilityStatus/status").and_then(Value::as_str).unwrap_or("");
    if status != "OK" {
        let reason = v
            .pointer("/playabilityStatus/reason")
            .and_then(Value::as_str)
            .unwrap_or(if status.is_empty() { "no answer" } else { status })
            .to_string();
        return Err(reason);
    }
    Ok((v, cpn))
}

/// Direct audio link for a song. Tries each client until one gives a link
/// that serves the whole song. `data_saver` prefers the smallest AAC stream.
///
/// If every client's link failed the whole-song check but there was a link,
/// that link is still returned: the downloader asks in 1 MB pieces and gets a
/// fresh link if one stops working, so it usually plays anyway.
pub fn resolve(video_id: &str, data_saver: bool) -> Result<Resolved, String> {
    let mut reasons = Vec::new();
    let mut partial: Option<Resolved> = None;
    for client in CLIENTS {
        let answer = match player(client, video_id) {
            Err(e) if e.to_lowercase().contains("bot") || e.to_lowercase().contains("login_required") => {
                // YouTube doubts this visitor id: get a fresh one, try once more.
                forget_visitor(client);
                player(client, video_id)
            }
            other => other,
        };
        let (v, cpn) = match answer {
            Ok(x) => x,
            Err(e) => {
                reasons.push(format!("{}: {e}", client.name));
                continue;
            }
        };
        match pick_audio(&v, &cpn, data_saver, client) {
            Ok(link) => match serves_whole_song(&link) {
                Ok(()) => return Ok(link),
                Err(why) => {
                    reasons.push(format!("{}: link check failed ({why})", client.name));
                    if partial.is_none() {
                        partial = Some(link);
                    }
                }
            },
            Err(e) => reasons.push(format!("{}: {e}", client.name)),
        }
    }
    if let Some(link) = partial {
        crate::diag::log(&format!("{video_id}: using an unchecked link — {}", reasons.join("; ")));
        return Ok(link);
    }
    let why = if reasons.is_empty() { "no stream".to_string() } else { reasons.join("; ") };
    crate::diag::log(&format!("{video_id}: no link — {why}"));
    Err(why)
}

/// Some links answer 403 past the first megabyte. Ask for the last byte.
fn serves_whole_song(link: &Resolved) -> Result<(), String> {
    let byte = match link.size {
        Some(s) if s > 1 => s - 1,
        _ => 2 * 1024 * 1024,
    };
    let mut req = crate::net::media_agent().get(&link.url).header("Range", &format!("bytes={byte}-{byte}"));
    for (k, v) in &link.headers {
        req = req.header(k.as_str(), v.as_str());
    }
    match req.config().http_status_as_error(false).build().call() {
        Ok(r) if r.status().is_success() || (link.size.is_none() && r.status().as_u16() == 416) => Ok(()),
        Ok(r) => Err(format!("HTTP {}", r.status().as_u16())),
        Err(e) => Err(e.to_string()),
    }
}

/// Choose the AAC (.m4a) audio stream from a player response.
fn pick_audio(player: &Value, cpn: &str, data_saver: bool, client: &Client) -> Result<Resolved, String> {
    let formats = player
        .pointer("/streamingData/adaptiveFormats")
        .and_then(Value::as_array)
        .ok_or("no streams")?;
    // AAC audio with a direct URL (no cipher). (tunebox's decoder has no Opus.)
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
    aac.sort_by_key(|f| f.get("bitrate").and_then(Value::as_u64).unwrap_or(0));
    // Skip dubbed / descriptive tracks when there's an original one.
    let original: Vec<&Value> = aac
        .iter()
        .copied()
        .filter(|f| f.pointer("/audioTrack/audioIsDefault").and_then(Value::as_bool).unwrap_or(true))
        .collect();
    let pool = if original.is_empty() { &aac } else { &original };
    let f = if data_saver { pool.first() } else { pool.last() }.ok_or("no stream")?;

    // used as given (like Mochy Desktop); the cpn isn't added to the link
    let _ = cpn;
    let url = f.get("url").and_then(Value::as_str).unwrap_or_default().to_string();
    let size = f
        .get("contentLength")
        .and_then(|v| v.as_str().and_then(|s| s.parse::<u64>().ok()).or_else(|| v.as_u64()));
    let lifetime = player
        .pointer("/streamingData/expiresInSeconds")
        .and_then(|v| v.as_str().and_then(|s| s.parse::<u64>().ok()).or_else(|| v.as_u64()))
        .unwrap_or(5 * 3600);
    let loudness_db = f
        .get("loudnessDb")
        .and_then(Value::as_f64)
        .or_else(|| player.pointer("/playerConfig/audioConfig/loudnessDb").and_then(Value::as_f64));
    Ok(Resolved {
        url,
        headers: vec![("User-Agent".into(), client.user_agent.into())],
        size,
        expires: now_unix() + lifetime.saturating_sub(60),
        loudness_db,
        client: client.name.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_best_original_aac() {
        let p = json!({
            "playabilityStatus": { "status": "OK" },
            "playerConfig": { "audioConfig": { "loudnessDb": -3.5 } },
            "streamingData": { "expiresInSeconds": "21540", "adaptiveFormats": [
                { "itag": 251, "mimeType": "audio/webm; codecs=\"opus\"", "bitrate": 140000, "url": "https://x/opus" },
                { "itag": 139, "mimeType": "audio/mp4; codecs=\"mp4a.40.5\"", "bitrate": 50000, "url": "https://x/139?a=1", "contentLength": "1200000" },
                { "itag": 140, "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "bitrate": 130000, "url": "https://x/140?a=1", "contentLength": "3400000" },
                { "itag": 140, "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "bitrate": 131000, "url": "https://x/dub", "audioTrack": { "audioIsDefault": false } },
                { "itag": 18, "mimeType": "video/mp4", "bitrate": 500000, "url": "https://x/video" }
            ]}
        });
        let r = pick_audio(&p, "CPN", false, &VISION_OS).unwrap();
        assert_eq!(r.url, "https://x/140?a=1");
        assert_eq!(r.size, Some(3_400_000));
        assert_eq!(r.loudness_db, Some(-3.5));
        assert!(r.expires > now_unix() + 21000);
        assert_eq!(r.headers[0].1, VISION_OS.user_agent);
        let small = pick_audio(&p, "CPN", true, &IPAD_OS).unwrap();
        assert!(small.url.starts_with("https://x/139"));
    }

    #[test]
    fn contexts_match_each_client() {
        let v = VISION_OS.context(Some("Cgt1"));
        assert_eq!(v["client"]["clientName"], "VISIONOS");
        assert_eq!(v["client"]["platform"], "MOBILE");
        assert_eq!(v["client"]["visitorData"], "Cgt1");
        let i = IPAD_OS.context(None);
        assert_eq!(i["client"]["deviceModel"], "iPad7,6");
        assert!(i["client"].get("clientScreen").is_none());
        let a = ANDROID.context(None);
        assert_eq!(a["client"]["androidSdkVersion"], 36);
        assert!(a.get("request").is_some());
    }
}
