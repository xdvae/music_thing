# Changelog

## v1.4.4

**Android**
- Lyrics still to come are a lighter grey, so they're easier to read ahead (in the card and full screen).
- Tapping a song in Up next or More like this plays it next instead of replacing the queue, so Previous goes back to the song you were listening to.
- "See all" is now a separate "Show all" button at the bottom of each card, away from the songs, so it's hard to hit a song by mistake.
- Previous restarts the song only after 5 seconds (press again to go back).

## v1.4.3

**Android**
- Fixed: closing Lyrics, Up next or More like this froze the app ("isn't responding"). On a touchscreen a tap could hand the animation an invalid number; finger speeds are now always checked, and a bug in one frame can no longer stop the app (it's written to the playback log instead).
- Those full-screen views now close only with the collapse button (or back) — no drag handle.
- Opening is much quicker: the opening animation takes under half a second, and the splash picture stays up until the app has drawn its first frame, so there's no black flash.

## v1.4.2

**Android**
- Fixed: the app could freeze ("tunebox isn't responding") when a song changed or you jumped around in it. Starting and stopping songs never waits on the audio any more.
- Lyrics, Up next and More like this now open full screen by growing out of their card, and shrink back into it. Each shows only its own content (no more tabs), with a collapse button at the top right; you can also drag the top down, or press back.
- New expand icon on the lyrics card (the old one didn't show on some phones).
- Opening the app: no black screen between the splash and the app. The glow behind the logo fades in softly before the logo flies to its place.
- Seeking also works on songs that load without a known size.

## v1.4.1

**Android**
- Fixed: closing the app from recent apps now really closes it (the music stops straight away), and opening it again no longer gets stuck on the splash screen.
- Fixed: seeking works right away, also while a song is still loading (it used to wait until about half the song had loaded).
- Fixed: a song you were playing when the app closed now continues from where it stopped, instead of from the start.
- 10-second back and forward buttons in the player.
- The player scrolls: lyrics in a card under the controls (tap or ⤢ to open them full screen), then Up next and More like this. Pulling down at the top closes the player.
- The full-screen lyrics / queue sheet can be dragged down to close.
- No more black screen while the app starts: the splash stays until the app is ready, then the logo flies into place over a loading skeleton. The opening animation now always plays in full.
- Haptics use the phone's vibration motor directly, so they work on every phone.
- Smoother animations: covers are scaled instead of redrawn while they move, and covers on screen are kept ready instead of rebuilt every frame.
- Braille is the new default cover style.

## v1.4.0

**Android**
- The notification and lock screen now show the song, its cover, a seek bar and previous / play-pause / next (headphone buttons too).
- Fixed: reopening the app after swiping it away from recent apps got stuck on the icon.
- Fixed: after opening lyrics, the next song's player opened straight on the lyrics instead of the song.
- Opening animation: the logo from the splash screen flies into place at the top of Home.
- In-app updates: tunebox checks GitHub for a new version, downloads it and opens Android's installer (Settings → About → Check for updates).
- Motion: the player follows your finger when you drag it up or down and keeps the speed when you let go (springs, interruptible); the cover flies between the mini player and the player; cover grows when playing and shrinks when paused; swipe the cover sideways to change songs; buttons press in; pages fade in; the tab marker slides. Haptics on taps. All can be turned off (Settings → Look → Motion).
- Themes: Classic (unchanged), Cover (the whole app takes the colour of the song playing), Gruvbox, Kanagawa, Everforest, Vinyl, OLED. The palette themes also draw the ASCII covers in their own colours.
- Fuller player: the song's colours drift slowly behind it, and a card shows the lyric being sung (or what's up next).

**Home**
- Charts: Top 50 Global, Viral 50, Top 50 India and Top Songs Global, matched to YouTube Music and refreshed every 12 hours.

**Desktop**
- Settings → About → updates: check for a new version and download it.

## v1.3.0

**Android**
- A new phone layout: tab bar (Home, Search, Library, Settings), a mini player, a full-screen player that slides up, action sheets for songs, and settings with switches and pickers. Desktop keeps its own layout.
- Fixed the app sometimes opening to a blank screen with only the icon (when Android reopened the app in a process that was still running).
- The layout now stays clear of the status bar, the navigation bar and the keyboard.
- Import from Spotify on a phone uses the file picker.
- Back button closes sheets and the player first.

**Playback**
- Songs that used to fail to start now play.
- When a song can't play, Settings shows a playback log.


## v1.2.0

**Android app (beta)**
- tunebox now runs on Android phones (64-bit, Android 8+), as `tunebox-android-arm64.apk`.
- Same app and features as desktop: instant play, lyrics, crossfade, Spotify import, ASCII covers.
- Keeps playing with the screen off or in another app, and moves on to the next song in the background.
- Media notification with previous / play-pause / next, also on the lock screen and for headphone buttons.
- The phone's back button goes back, and leaves the app (still playing) from Home.
- No yt-dlp needed: songs stream and download straight from YouTube.

**Desktop**
- yt-dlp is now only a backup: songs play even without it.


## v1.1.0

**Playback**
- Faster, more reliable instant play; a song that stops mid-way picks up from where it was.
- Crossfade (2, 4, 6, 8 or 12 s).
- Skip silence: long quiet gaps inside songs are skipped, and the clock and lyrics stay in sync.
- Even out volume using YouTube's loudness data.
- Equaliser presets: bass boost, bass + treble, vocals, treble, warm.
- Remember shuffle between restarts. With shuffle on, the next song is picked in advance, so it preloads and crossfades too.
- Songs keep changing on time while the window is minimized.

**Lyrics**
- Six free sources, asked at once: BetterLyrics, Unison, LRCLIB, SimpMusic, NetEase and YouTube Music. Word-by-word lyrics win over line-synced ones, and line-synced lyrics win over plain text. You can choose one source in Settings.
- Word-by-word karaoke highlighting.
- The lyrics scroll with the song, and you can scroll them yourself (following resumes after a few seconds, or press `↓ now`). Click a line to jump to it.
- Lyrics size setting.

**Import from Spotify** (new page)
- Paste a playlist or album link, drop or open a Spotify data export (`YourLibrary.json`, `Playlist1.json`), an Exportify CSV or an "Artist - Title" list, or sign in with your own Spotify app for every liked song.
- Each song is matched on YouTube Music by title, artist and length, then added to Liked songs. Songs that couldn't be matched are listed so you can search for them.

**Look**
- Full-colour ASCII covers in each picture's own colours (can be turned off).
- New ASCII styles: detailed, braille and dither, seven in all. Settings shows a live preview of each style.
- Every screen now resizes properly: icon-only sidebar on narrow windows, grids that reflow, a compact Now Playing screen, and a bottom bar that keeps what fits. The minimum window size is now 560 × 440.
- Settings rows wrap instead of overlapping, and the settings page is no longer cut off at the bottom.
- Light song colours get dark text on the home card, so it stays readable.

**Memory**
- Uses less RAM: big system fonts for other scripts load only when a song needs them, ASCII art uses a few fixed text sizes, covers take less memory, and stream buffers are sized to the song.


## v1.0.0: first public release

**Playback**
- Instant play.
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
