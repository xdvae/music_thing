# tunebox

A small desktop music player in Rust, for Windows and Linux. Search YouTube Music and the songs stream straight away. The whole UI is drawn in colourful ASCII: album covers, the progress bar, volume, the visualizer and the buttons.

## Features

- **Instant play, like Mochy.** Songs are fetched the way Mochy does it (through NewPipe): tunebox asks YouTube for the stream as the Android YouTube app, which gives a direct audio link in one quick request, with no yt-dlp. yt-dlp is only a fallback and what the download button uses. On top of that, tunebox looks up the direct audio links of songs you're likely to play next: top search results, whatever you hover, the next song in the queue. When you press play, the audio comes straight from YouTube's servers and starts in well under a second. Songs that weren't looked up yet still stream through yt-dlp.
- **Streams songs, saves nothing.** Audio is held in memory while it plays. The next song in the queue starts loading early so tracks change without a gap.
- **Downloads only when you ask.** Use `[ v save ]` in the player or right-click → Download. Downloaded songs show up under **Downloads** and play offline.
- **ASCII covers** in colour, with five character styles (classic, blocks, dots, binary, lines).
- **Home recommendations** come from YouTube Music's song radio, seeded with what you've played and liked: *Mixed for you*, *Because you played …* and *From your likes*. When the queue ends, similar songs keep playing (you can turn that off).
- **Search** shows suggestions as you type (YouTube Music suggestions plus matches from your own library), song and album results, and accepts pasted YouTube links.
- **Album pages:** click an album name anywhere, or use the Albums tab in search.
- **Right-click any song** for play, play next, add to queue, like, download, go to album, search artist and copy link.
- **Now Playing:** poster layout, visualizer, volume, up next, and lyrics. Click any lyric line to jump to it.
- **Settings:** skip length, volume step, audio quality, instant play, autoplay, accent colour, ASCII style, interface size, visualizer, start in full screen, search source, suggestions, download folder, clearing history and likes, and updating yt-dlp.
- Picks up where you left off: the last song, queue and position come back when you reopen the app.
- Full screen (`F11`), shuffle, repeat (all / one), and back/forward that remember each page's results.

### Keys

| Key | |
|---|---|
| `/` | search |
| `Space` | play / pause |
| `←` `→` | skip 10 s (adjustable); hold to scrub |
| `↑` `↓` | volume |
| `F11` | full screen |
| `Esc` | close / leave Now Playing |
| mouse back / forward | go back / forward |

## How it works

```
search box ─► ytmusic.rs (YouTube Music InnerTube API) ─► results
                 └─ fails? ─► yt-dlp "ytsearch"

play ─► yt-dlp -o -  (stdout) ─► stream.rs memory buffer ─► rodio decoder ─► speakers
                                        └─ download button: write buffer to Downloads
```

| File | What it does |
|---|---|
| `src/stream.rs` | Streams a song into memory, either directly from a looked-up link or through yt-dlp. `MemReader` makes the decoder wait for bytes that haven't arrived yet. |
| `src/innertube.rs` | Fast stream links from YouTube's Android client (the NewPipe/Mochy method). |
| `src/resolve.rs` | Looks up direct audio links ahead of time, for instant play. |
| `src/settings.rs` | Settings, saved to settings.json. |
| `src/ytmusic.rs` | YouTube Music search, the same request the music.youtube.com page sends. |
| `src/ytdlp.rs` | Runs yt-dlp. It handles YouTube's signatures, tokens and JS challenge. |
| `src/art.rs` | Fetches covers and turns them into ASCII. |
| `src/ui.rs` | All the screens. |
| `src/theme.rs` | Colours, the per-song colour pairs, fonts. |
| `src/tap.rs` | Listens to the audio for the visualizer. |
| `src/lyrics.rs` | LRCLIB lyrics. |
| `src/store.rs` | Liked / history / volume. |

## Getting it

**Windows:** open the repo's **Actions** tab, pick the latest run, and download **TuneBox-Windows**. It has `tunebox.exe`, `yt-dlp.exe` and `deno.exe`. Keep the three files together and run `tunebox.exe`.

**Build it yourself:** you need Rust. On Linux, also `libasound2-dev` / `alsa-lib-devel`. Run `cargo run --release`. You'll also need yt-dlp, plus Deno or Node (yt-dlp needs a JS runtime for YouTube), either on your PATH or next to the binary. `build-windows.bat` builds and bundles everything on Windows.

## Troubleshooting

- **Songs won't load:** update yt-dlp (`yt-dlp -U`) and make sure `deno.exe` is next to the app.
- **Seeking says "still loading":** you can seek once the whole song is in memory, usually a few seconds after it starts.

Fonts: Inter and JetBrains Mono (SIL Open Font License, see `assets/fonts`).
