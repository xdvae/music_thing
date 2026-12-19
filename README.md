<p align="center">
  <img src="docs/screenshots/icon.png" width="128" alt="tunebox icon">
</p>

<h1 align="center">tunebox</h1>

<p align="center">
  A fast, minimal desktop music player with an ASCII art look.<br>
  Search YouTube Music, click a song, and it plays right away.<br>
  For Windows and Linux. Built in Rust.
</p>

<p align="center">
  <a href="https://github.com/xdvae/music_thing/releases/latest/download/tunebox-windows-x64.zip"><b>⬇ Download for Windows</b></a>
  &nbsp;·&nbsp;
  <a href="https://github.com/xdvae/music_thing/releases/latest/download/tunebox-linux-x64.tar.gz"><b>⬇ Download for Linux</b></a>
  &nbsp;·&nbsp;
  <a href="https://github.com/xdvae/music_thing/releases">All releases</a>
</p>

![tunebox home screen](docs/screenshots/home.png)

## Install

### Windows
1. **[Download tunebox-windows-x64.zip](https://github.com/xdvae/music_thing/releases/latest/download/tunebox-windows-x64.zip)**
2. Right-click the zip → **Extract All**.
3. Open the `tunebox` folder and double-click **`tunebox.exe`**.

The first time, Windows may say *"Windows protected your PC"*, because the app isn't code-signed. Click **More info → Run anyway**.

Nothing to install. Keep `tunebox.exe`, `yt-dlp.exe` and `deno.exe` together in the same folder. To pin it, right-click `tunebox.exe` → **Pin to Start** or **Pin to taskbar**.

### Linux
```bash
curl -LO https://github.com/xdvae/music_thing/releases/latest/download/tunebox-linux-x64.tar.gz
tar xzf tunebox-linux-x64.tar.gz
./tunebox/tunebox
```
You need a normal desktop with sound (ALSA or PulseAudio/PipeWire).

## Features

- **Instant play.** Songs stream straight from YouTube, the same way the Android app Mochy Music (via NewPipe) gets them, and start in under a second. Nothing is saved unless you choose to download.
- **ASCII everything.** Album covers become coloured characters, and the progress bar, volume, visualizer and buttons are text too. There are five character styles and six accent colours.
- **Recommendations** built from YouTube Music's song radio, based on what you play and like: *Mixed for you*, *Because you played…*, *From your likes*. When the queue ends, similar songs keep playing.
- **Search with suggestions** as you type: songs, albums, and matches from your own library. You can also paste a YouTube link.
- **Album pages**, plus **liked songs**, **recently played** and **downloads** (downloads play offline).
- **Right-click any song** to play next, add to queue, like, download, go to album, search artist or copy link.
- **Now Playing screen** with a big poster layout, a visualizer, *More like this*, the queue, and synced lyrics. Click a lyric line to jump to it.
- **Picks up where you left off.** It remembers the last song, queue and position.
- Full screen, shuffle, repeat, and a settings page for everything.

| | |
|---|---|
| ![Now playing](docs/screenshots/now-playing.png) | ![Lyrics](docs/screenshots/lyrics.png) |
| **Now Playing** with *More like this* | **Synced lyrics**: click a line to jump |
| ![Search](docs/screenshots/search.png) | ![Suggestions](docs/screenshots/suggestions.png) |
| **Search** | **Suggestions** while typing |
| ![Right-click menu](docs/screenshots/right-click.png) | ![Settings](docs/screenshots/settings.png) |
| **Right-click** any song | **Settings** |

## Keys

| Key | What it does |
|---|---|
| `/` | Search |
| `Space` | Play / pause |
| `←` `→` | Skip back / forward (10 s by default). Hold to scrub. |
| `↑` `↓` | Volume |
| `F11` | Full screen |
| `Esc` | Close / leave Now Playing |
| Mouse back / forward | Go back / forward |

## Troubleshooting

- **A song won't play.** Open Settings → **update yt-dlp**, then try again. YouTube changes things often.
- **"Still loading — you can seek in a moment."** You can seek once a song has fully loaded, usually a couple of seconds after it starts.
- **Where are my files?** Downloads go to `Downloads\tunebox` (you can change it in Settings). Liked songs, history and settings are under Settings → **open data folder**.
- **Found a bug?** [Open an issue](https://github.com/xdvae/music_thing/issues) with a screenshot. If tunebox crashed, attach `crash.log` from the data folder.

## How it works

```
search ─► YouTube Music API (InnerTube, WEB_REMIX) ─► songs, albums, suggestions, radio
play   ─► InnerTube player (Android client, the NewPipe method) ─► direct audio link
           └─ if that fails ─► yt-dlp
       ─► audio streamed into memory ─► rodio decoder ─► speakers
```

| File | What it does |
|---|---|
| `src/innertube.rs` | Fast stream links from YouTube's Android client (the NewPipe / Mochy method) |
| `src/ytmusic.rs` | YouTube Music search, albums, suggestions and song radio |
| `src/stream.rs` | Streams a song into memory and plays it while it arrives |
| `src/resolve.rs` | Looks up links ahead of time for songs you're likely to play |
| `src/ytdlp.rs` | yt-dlp, used as a fallback and for downloads |
| `src/art.rs` | Turns cover images into ASCII art |
| `src/ui.rs` | Every screen |
| `src/theme.rs` | Colours, per-song palettes, fonts |
| `src/settings.rs`, `src/store.rs` | Settings, liked songs, history, downloads, last session |
| `src/lyrics.rs` | Lyrics from [LRCLIB](https://lrclib.net) |

## Build from source

You need [Rust](https://rustup.rs). On Linux you also need the ALSA headers (`sudo apt install libasound2-dev pkg-config`).

```bash
git clone https://github.com/xdvae/music_thing
cd music_thing
cargo run --release
```

For playback fallback and downloads, put `yt-dlp` and `deno` on your PATH or next to the binary. On Windows, `build-windows.bat` builds the app and fetches both.

To release a new version, bump `version` in `Cargo.toml`, update `CHANGELOG.md` and `docs/release-notes.md`, then push to `main`. GitHub Actions builds the Windows and Linux downloads and publishes them as a new release.

## Credits

- [yt-dlp](https://github.com/yt-dlp/yt-dlp) and [NewPipe Extractor](https://github.com/TeamNewPipe/NewPipeExtractor) for figuring out how YouTube works
- [Mochy Music](https://github.com/realidkroo/Mochy-Music) for the inspiration
- [egui](https://github.com/emilk/egui), [rodio](https://github.com/RustAudio/rodio) and [symphonia](https://github.com/pdeljanov/Symphonia)
- Fonts: [Inter](https://github.com/rsms/inter) and [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono) (SIL Open Font License)
- Lyrics: [LRCLIB](https://lrclib.net)

tunebox is a personal project and isn't affiliated with YouTube or Google. Please respect the rights of artists and YouTube's terms in your country.
