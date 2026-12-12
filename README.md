# TuneBox

A tiny desktop music player in Rust: search YouTube Music, click a song, it plays.
Runs on Linux and Windows.

## How it works

It borrows the two ideas behind the projects it's modelled on:

| Piece | Inspired by | What it does here |
|---|---|---|
| **Search** | Mochy Music (talks to YouTube Music's private InnerTube API) | `src/ytmusic.rs` sends the same JSON request music.youtube.com's web app sends, with the "Songs" filter, and pulls title / artist / album / duration out of the reply. |
| **Getting the audio** | yt-dlp | `src/ytdlp.rs` runs yt-dlp to download the song's audio (AAC `.m4a`) into a cache folder. yt-dlp handles YouTube's signatures, tokens and JS challenges, which change often. |
| **Playback** | — | `rodio` (with the symphonia decoder) plays the file. No ffmpeg needed. |
| **UI** | — | `egui` / `eframe`. |

If the YouTube Music search fails, it falls back to a plain YouTube search through yt-dlp.

```
 search box ──► ytmusic.rs (InnerTube) ──► results list
                   └─ on failure ─► yt-dlp "ytsearch"
 click song ──► yt-dlp downloads .m4a to cache ──► rodio plays it
```

Songs are cached, so playing one again is instant. Cache folder:
- Linux: `~/.cache/tunebox/audio/`
- Windows: `%LOCALAPPDATA%\tunebox\cache\audio\`

## What you need

1. **Rust** (stable): https://rustup.rs
2. **yt-dlp**, either on your PATH or placed next to the `tunebox` executable.
   - Windows: download `yt-dlp.exe` from https://github.com/yt-dlp/yt-dlp/releases
   - Linux: `pipx install "yt-dlp[default]"`, or download the `yt-dlp` binary from the same page
3. **A JavaScript runtime for yt-dlp**: YouTube now needs one. Install **Deno** (https://deno.com); Node or Bun also work.
4. **ffmpeg** (optional): only used if a song has no `.m4a` audio, to convert it to mp3.

Linux only, to build: ALSA headers.
```bash
# Debian/Ubuntu
sudo apt install libasound2-dev pkg-config
# Fedora
sudo dnf install alsa-lib-devel
# Arch
sudo pacman -S alsa-lib
```

## Build & run

```bash
cargo run --release
```

The binary ends up in `target/release/tunebox` (or `tunebox.exe` on Windows).
To share it, put `yt-dlp` / `yt-dlp.exe` in the same folder.

## Using it

- Type, press **Enter** → results
- Click **▶** (or double-click a row) to play
- **Space** = play/pause, ⏮ ⏭ = previous/next, drag the bar to seek
- When a song ends, the next result plays

## Ideas for next steps

- Stream while downloading, so playback starts sooner
- Download the next song in the background while the current one plays (gapless)
- Album art: the InnerTube reply already has thumbnail URLs
- Queue view, playlists, a library saved to disk
- Lyrics (LRCLIB), media keys / MPRIS on Linux, SMTC on Windows

## Troubleshooting

- **"yt-dlp not found"**: put it on PATH or next to the app.
- **Songs won't load / "Sign in to confirm you're not a bot"**: update yt-dlp (`yt-dlp -U`) and make sure Deno is installed.
- **Search says "results from YouTube (yt-dlp)"**: the YouTube Music request failed (the API changed or your network blocks it). Search still works, just without album info.
