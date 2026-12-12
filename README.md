# tunebox

A small desktop music player in Rust, for Windows and Linux. Search YouTube Music and the songs stream straight away. The whole UI is drawn in colourful ASCII: album covers, the progress bar, volume, the visualizer and the buttons.

## Features

- **Streams songs, saves nothing.** Audio goes from yt-dlp straight into memory and starts playing after the first ~150 KB. When the song ends it's dropped. The next song in the queue starts loading in memory early so tracks change without a gap.
- **Download only when you ask.** The `[ v save ]` button on the Now Playing screen saves the song to `Downloads/tunebox/`.
- **ASCII covers.** Each song's cover image becomes coloured characters (` .:-=+*x#%@`). The background turns into empty space and the subject into dense characters. Songs without a cover get a pattern generated from their id.
- Home: last played, *jump back in*, and more from the artist you played last.
- Search: YouTube Music search (songs, with artist/album/length). You can also paste a YouTube link.
- Library: liked songs and recently played, saved in a small JSON file (no audio).
- Now Playing: big poster layout, a visualizer that reacts to the music, up next, and lyrics (synced when [LRCLIB](https://lrclib.net) has them).
- Shuffle, repeat (all / one), seek (once the song has fully loaded), volume (drag or scroll).

### Keys

| Key | |
|---|---|
| `/` | search |
| `Space` | play / pause |
| `←` `→` | seek 5 s |
| `Esc` | leave Now Playing |

## How it works

```
search box ─► ytmusic.rs (YouTube Music InnerTube API) ─► results
                 └─ fails? ─► yt-dlp "ytsearch"

play ─► yt-dlp -o -  (stdout) ─► stream.rs memory buffer ─► rodio decoder ─► speakers
                                        └─ download button: write buffer to Downloads
```

| File | What it does |
|---|---|
| `src/stream.rs` | Streams a song into memory. `MemReader` makes the decoder wait for bytes that haven't arrived yet. |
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
