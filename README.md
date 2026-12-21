<p align="center">
  <img src="docs/screenshots/icon.png" width="128" alt="tunebox icon">
</p>

<h1 align="center">tunebox</h1>

<p align="center">
  A fast, minimal desktop music player with an ASCII art look.<br>
  Search YouTube Music, click a song, and it plays right away.<br>
  For Windows, Linux and Android. Built in Rust.
</p>

<p align="center">
  <a href="https://github.com/xdvae/music_thing/releases/latest/download/tunebox-windows-x64.zip"><b>⬇ Download for Windows</b></a>
  &nbsp;·&nbsp;
  <a href="https://github.com/xdvae/music_thing/releases/latest/download/tunebox-linux-x64.tar.gz"><b>⬇ Download for Linux</b></a>
  &nbsp;·&nbsp;
  <a href="https://github.com/xdvae/music_thing/releases/latest/download/tunebox-android-arm64.apk"><b>⬇ Download for Android</b></a> (beta)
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

### Android (beta)
1. On your phone, download **[tunebox-android-arm64.apk](https://github.com/xdvae/music_thing/releases/latest/download/tunebox-android-arm64.apk)** and open it.
2. If asked, allow your browser to install apps, then tap **Install**. (Play Protect may warn about an unknown app; tap **Install anyway**.)
3. Allow notifications so the player shows on your lock screen.

Needs Android 8 or newer on a 64-bit phone (almost every phone from the last few years). It has its own phone layout (tabs, mini player, full-screen player) with the same features as desktop. Music keeps playing with the screen off, and the notification has previous / play-pause / next. If a song won't play, Settings → Playback log says why. Downloads go to the app's own `Music` folder. New versions install over the old one, and the app tells you when one is out (Settings → About → Check for updates). Settings → Theme has Classic, Cover (colours from the song playing), Gruvbox, Kanagawa, Everforest, Vinyl and OLED.

## Features

- **Instant play.** Songs stream straight from YouTube the way Mochy Desktop does it: one small request as YouTube's visionOS app (then the iPad and Android apps if needed) gives a direct audio link, which is checked and streamed in 1 MB pieces. Songs start in well under a second. Nothing is saved unless you choose to download.
- **Crossfade, skip silence, even volume, equaliser.** Blend songs into each other (2–12 s), jump over long silent gaps, play every song at the same loudness, and pick an EQ preset.
- **ASCII everything.** Album covers become characters in the picture's own colours, and the progress bar, volume, visualizer and buttons are text too. Seven character styles (classic, detailed, braille, blocks, dots, dither, binary) and six accent colours.
- **Better lyrics.** Word-by-word karaoke lyrics where available, from free sources that need no account: BetterLyrics, Unison, LRCLIB, SimpMusic, NetEase and YouTube Music. They scroll with the song (scroll yourself any time) and you can click a line to jump to it.
- **Import from Spotify.** Bring over your liked songs or playlists: paste a playlist link, drop a Spotify data export / Exportify CSV on the window, or sign in with your own free Spotify app. Each song is matched on YouTube Music and added to Liked songs.
- **Fits any window.** Every screen resizes properly, down to a small window: the sidebar turns into icons, grids reflow, and the player keeps what matters.
- **Recommendations** built from YouTube Music's song radio, based on what you play and like: *Mixed for you*, *Because you played…*, *From your likes*. When the queue ends, similar songs keep playing.
- **Search with suggestions** as you type: songs, albums, and matches from your own library. You can also paste a YouTube link.
- **Album pages**, plus **liked songs**, **recently played** and **downloads** (downloads play offline).
- **Right-click any song** to play next, add to queue, like, download, go to album, search artist or copy link.
- **Now Playing screen** with a big poster layout, a visualizer, *More like this*, the queue and lyrics.
- **Picks up where you left off.** It remembers the last song, queue and position.
- Full screen, shuffle, repeat, and a settings page for everything.

| | |
|---|---|
| ![Now playing](docs/screenshots/now-playing.png) | ![Small window](docs/screenshots/small-window.png) |
| **Now Playing** with word-by-word lyrics | **Small windows** work too |
| ![Search](docs/screenshots/search.png) | ![Suggestions](docs/screenshots/suggestions.png) |
| **Search** | **Suggestions** while typing |
| ![Import from Spotify](docs/screenshots/import.png) | ![Settings](docs/screenshots/settings.png) |
| **Import from Spotify** | **Settings**, with live ASCII style previews |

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
| Drop a file on the window | Import a Spotify export |

## Troubleshooting

- **A song won't play.** Open Settings → **update yt-dlp**, then try again. YouTube changes things often.
- **"Still loading — you can seek in a moment."** You can seek once a song has fully loaded, usually a couple of seconds after it starts.
- **Spotify sign-in.** Create an app at [developer.spotify.com/dashboard](https://developer.spotify.com/dashboard), add `http://127.0.0.1:5588/callback` as a redirect URI, and paste its Client ID in *Import from Spotify*. tunebox doesn't use Spotify's own app ID (that's against Spotify's terms), so this one-time step is needed for the full liked-songs list. Links and exports work without it.
- **Where are my files?** Downloads go to `Downloads\tunebox` (you can change it in Settings). Liked songs, history and settings are under Settings → **open data folder**.
- **Found a bug?** [Open an issue](https://github.com/xdvae/music_thing/issues) with a screenshot. If tunebox crashed, attach `crash.log` from the data folder.

## How it works

```
search ─► YouTube Music API (InnerTube, WEB_REMIX) ─► songs, albums, suggestions, radio
play   ─► InnerTube player as visionOS → iPadOS → Android ─► direct audio link (checked)
           └─ if those fail ─► yt-dlp
       ─► 1 MB range requests into memory ─► decoder ─► effects (EQ, fades, skip silence) ─► speakers
lyrics ─► BetterLyrics · Unison · LRCLIB · SimpMusic · NetEase · YouTube Music, all at once ─► best one wins
```

| File | What it does |
|---|---|
| `src/innertube.rs` | Fast stream links from YouTube's visionOS / iPad / Android clients (the Mochy Desktop method) |
| `src/ytmusic.rs` | YouTube Music search, albums, suggestions and song radio |
| `src/stream.rs` | Streams a song into memory and plays it while it arrives |
| `src/resolve.rs` | Looks up links ahead of time for songs you're likely to play |
| `src/ytdlp.rs` | yt-dlp, used as a fallback and for downloads |
| `src/fx.rs` | Crossfade, skip silence, loudness evening and the equaliser |
| `src/spotify.rs` | Spotify import: links, export files, sign-in, matching |
| `src/art.rs` | Turns cover images into colour ASCII art |
| `src/ui.rs` | Every screen |
| `src/theme.rs` | Colours, per-song palettes, fonts |
| `src/settings.rs`, `src/store.rs` | Settings, liked songs, history, downloads, last session |
| `src/lyrics.rs` | Lyrics from six free sources, with word timing |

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
- [Mochy Music](https://github.com/realidkroo/Mochy-Music) and [Mochy Desktop](https://github.com/ryukeicii/Mochy-Desktop) for the inspiration and the instant-play approach
- [better-lyrics](https://github.com/better-lyrics/better-lyrics) for its lyrics service, and [Square](https://github.com/Lelonio/Square) for the idea of importing Spotify likes (tunebox has its own code for both)
- [egui](https://github.com/emilk/egui), [rodio](https://github.com/RustAudio/rodio) and [symphonia](https://github.com/pdeljanov/Symphonia)
- Fonts: [Inter](https://github.com/rsms/inter) and [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono) (SIL Open Font License)
- Braille glyphs from [DejaVu Sans](https://dejavu-fonts.github.io) (free licence, see `assets/fonts`)
- Lyrics: [BetterLyrics](https://better-lyrics.boidu.dev), Unison, [LRCLIB](https://lrclib.net), [SimpMusic](https://github.com/maxrave-dev/SimpMusic), NetEase and YouTube Music

tunebox is a personal project and isn't affiliated with YouTube or Google. Please respect the rights of artists and YouTube's terms in your country.
