use serde::{Deserialize, Serialize};

/// One song in search results / the play queue.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    /// YouTube video id, e.g. "dQw4w9WgXcQ".
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_secs: Option<u64>,
    /// Cover image URL, if the search gave us one.
    #[serde(default)]
    pub thumbnail: Option<String>,
    /// YouTube Music album page id ("MPREb_…"), when known.
    #[serde(default)]
    pub album_id: Option<String>,
}

/// An album in search results.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Album {
    pub browse_id: String,
    pub title: String,
    pub artist: String,
    /// "Album", "EP", "Single"…
    pub kind: String,
    pub year: String,
    pub thumbnail: Option<String>,
}

impl Album {
    pub fn cover_url(&self) -> String {
        match &self.thumbnail {
            Some(t) if t.contains("googleusercontent") => match t.rfind("=w") {
                Some(i) => format!("{}=w240-h240-l90-rj", &t[..i]),
                None => t.clone(),
            },
            Some(t) => t.clone(),
            None => String::new(),
        }
    }
}

impl Track {
    pub fn watch_url(&self) -> String {
        format!("https://www.youtube.com/watch?v={}", self.id)
    }

    /// Cover image to turn into ASCII art: the search thumbnail at a bigger
    /// size, or YouTube's own video thumbnail.
    pub fn cover_url(&self) -> String {
        if let Some(t) = &self.thumbnail {
            // googleusercontent URLs end in "=w60-h60-..."; ask for a bigger one.
            if t.contains("googleusercontent") {
                if let Some(i) = t.rfind("=w") {
                    return format!("{}=w240-h240-l90-rj", &t[..i]);
                }
            }
            return t.clone();
        }
        format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", self.id)
    }
}

/// "3:45" / "1:02:03" -> seconds.
pub fn parse_clock(s: &str) -> Option<u64> {
    let s = s.trim();
    if s.is_empty() || !s.contains(':') {
        return None;
    }
    let mut total = 0u64;
    for part in s.split(':') {
        if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        total = total * 60 + part.parse::<u64>().ok()?;
    }
    Some(total)
}

/// seconds -> "3:45" / "1:02:03"
pub fn fmt_clock(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, (secs / 60) % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_roundtrip() {
        assert_eq!(parse_clock("3:45"), Some(225));
        assert_eq!(parse_clock("1:02:03"), Some(3723));
        assert_eq!(parse_clock("Album"), None);
        assert_eq!(parse_clock("12"), None);
        assert_eq!(fmt_clock(225), "3:45");
        assert_eq!(fmt_clock(3723), "1:02:03");
    }
}
