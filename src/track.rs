/// One song in search results / the play queue.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    /// YouTube video id, e.g. "dQw4w9WgXcQ".
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_secs: Option<u64>,
}

impl Track {
    pub fn watch_url(&self) -> String {
        format!("https://www.youtube.com/watch?v={}", self.id)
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
