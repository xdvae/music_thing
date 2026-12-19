# Changelog

## v1.0.0: first public release

**Playback**
- Instant play. Stream links come from YouTube's Android client (the NewPipe / Mochy method), with yt-dlp as the fallback.
- Links for likely next songs are looked up in the background. The next song in the queue starts loading early so tracks change without a gap.
- Songs stream into memory. Nothing is saved unless you download.
- Seeking never freezes the window. Seeking to the end moves on to the next song.
- Shuffle, repeat (all / one), and similar songs keep playing when the queue ends.
- The last song, queue and position are restored when you reopen the app.

**Library**
- Liked songs, recently played, and downloads (which play offline).
- Download button in the player, and right-click → Download.

**Discover**
- YouTube Music search with song and album tabs, and suggestions while you type.
- Album pages.
- Home recommendations from song radio: *Mixed for you*, *Because you played…*, *From your likes*.
- *More like this* under the playing song.

**Look**
- ASCII album covers in per-song colours, five character styles and six accent colours.
- Now Playing poster layout with visualizer, queue and synced lyrics (click a line to jump).
- Full screen (F11), interface size setting, and an app icon.

**Controls**
- Right-click menu on every song.
- Keys: `/` search, space, ← → skip (hold to scrub), ↑ ↓ volume, F11, Esc, mouse back/forward.
- Settings page.
