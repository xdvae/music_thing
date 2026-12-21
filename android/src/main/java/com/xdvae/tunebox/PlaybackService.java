package com.xdvae.tunebox;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.drawable.Icon;
import android.media.MediaMetadata;
import android.media.session.MediaSession;
import android.media.session.PlaybackState;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;
import android.os.SystemClock;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;

/**
 * Keeps tunebox playing in the background and shows the media notification
 * (cover, title, previous / play-pause / next and a seek bar — also on the
 * lock screen and for headphone buttons). It asks the Rust side what's
 * playing once a second; the audio itself is played by Rust.
 */
public class PlaybackService extends Service {
    private static final String CHANNEL = "playback";
    private static final int ID = 1;
    private static final String ACTION_CMD = "com.xdvae.tunebox.CMD";

    private MediaSession session;
    private PowerManager.WakeLock wakeLock;
    private final Handler handler = new Handler(Looper.getMainLooper());

    // what's shown now
    private String id = "", title = "", artist = "", coverUrl = "";
    private boolean playing = false;
    private long durMs = 0;
    private Bitmap cover;

    static void start(Context c) {
        try {
            c.startForegroundService(new Intent(c, PlaybackService.class));
        } catch (Exception ignored) {
        }
    }

    static void stop(Context c) {
        c.stopService(new Intent(c, PlaybackService.class));
    }

    private final Runnable poll = new Runnable() {
        @Override
        public void run() {
            try {
                refresh(MainActivity.nativeState());
            } catch (Throwable ignored) {
            }
            handler.postDelayed(this, 1000);
        }
    };

    @Override
    public void onCreate() {
        super.onCreate();
        NotificationManager nm = getSystemService(NotificationManager.class);
        NotificationChannel ch = new NotificationChannel(CHANNEL, "Playback", NotificationManager.IMPORTANCE_LOW);
        ch.setShowBadge(false);
        nm.createNotificationChannel(ch);

        session = new MediaSession(this, "tunebox");
        session.setCallback(new MediaSession.Callback() {
            @Override public void onPlay() { MainActivity.nativeCommand(4, 0); }
            @Override public void onPause() { MainActivity.nativeCommand(5, 0); }
            @Override public void onSkipToNext() { MainActivity.nativeCommand(1, 0); }
            @Override public void onSkipToPrevious() { MainActivity.nativeCommand(2, 0); }
            @Override public void onSeekTo(long pos) { MainActivity.nativeCommand(3, pos); }
        });
        session.setActive(true);

        PowerManager pm = getSystemService(PowerManager.class);
        wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "tunebox:playback");
        wakeLock.setReferenceCounted(false);
        handler.post(poll);
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent != null && ACTION_CMD.equals(intent.getAction())) {
            MainActivity.nativeCommand(intent.getIntExtra("cmd", 0), 0);
        }
        show(0);
        return START_NOT_STICKY;
    }

    /** "id\u001ftitle\u001fartist\u001fplaying\u001fposMs\u001fdurMs\u001fcoverUrl" */
    private void refresh(String s) {
        String[] f = s == null ? new String[0] : s.split("\u001f", -1);
        if (f.length < 7) {
            if (!id.isEmpty()) {
                id = ""; title = ""; artist = ""; playing = false; cover = null;
                show(0);
            }
            return;
        }
        boolean p = "1".equals(f[3]);
        long pos = parse(f[4]);
        long dur = parse(f[5]);
        boolean changed = !f[0].equals(id) || p != playing || dur != durMs || !f[1].equals(title);
        if (!f[0].equals(id)) {
            cover = null;
            loadCover(f[0], f[6]);
        }
        id = f[0]; title = f[1]; artist = f[2]; playing = p; durMs = dur; coverUrl = f[6];
        if (changed) {
            show(pos);
        } else {
            setState(pos);
        }
        if (playing) {
            if (!wakeLock.isHeld()) wakeLock.acquire(6 * 60 * 60 * 1000L);
        } else if (wakeLock.isHeld()) {
            wakeLock.release();
        }
    }

    private static long parse(String s) {
        try { return Long.parseLong(s); } catch (Exception e) { return 0; }
    }

    private void loadCover(final String forId, final String url) {
        if (url == null || url.isEmpty()) return;
        new Thread(() -> {
            try {
                HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
                c.setConnectTimeout(8000);
                c.setReadTimeout(8000);
                try (InputStream in = c.getInputStream()) {
                    Bitmap b = BitmapFactory.decodeStream(in);
                    if (b == null) return;
                    // YouTube thumbnails are 4:3 with bars: keep the middle square
                    int side = Math.min(b.getWidth(), b.getHeight());
                    if (Math.abs((float) b.getWidth() / b.getHeight() - 4f / 3f) < 0.05f) side = b.getHeight() * 3 / 4;
                    Bitmap sq = Bitmap.createBitmap(b, (b.getWidth() - side) / 2, (b.getHeight() - side) / 2, side, side);
                    handler.post(() -> {
                        if (forId.equals(id)) {
                            cover = sq;
                            show(-1);
                        }
                    });
                }
            } catch (Exception ignored) {
            }
        }).start();
    }

    private void setState(long pos) {
        if (pos < 0) return;
        session.setPlaybackState(new PlaybackState.Builder()
                .setActions(PlaybackState.ACTION_PLAY | PlaybackState.ACTION_PAUSE | PlaybackState.ACTION_PLAY_PAUSE
                        | PlaybackState.ACTION_SKIP_TO_NEXT | PlaybackState.ACTION_SKIP_TO_PREVIOUS | PlaybackState.ACTION_SEEK_TO)
                .setState(playing ? PlaybackState.STATE_PLAYING : PlaybackState.STATE_PAUSED, pos, playing ? 1f : 0f, SystemClock.elapsedRealtime())
                .build());
    }

    private PendingIntent cmd(int code) {
        Intent i = new Intent(this, PlaybackService.class).setAction(ACTION_CMD).putExtra("cmd", code);
        return PendingIntent.getService(this, 10 + code, i, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    private Notification.Action action(int icon, String label, int code) {
        return new Notification.Action.Builder(Icon.createWithResource(this, icon), label, cmd(code)).build();
    }

    /** Rebuild the notification. `pos` < 0 keeps the session's position. */
    private void show(long pos) {
        MediaMetadata.Builder md = new MediaMetadata.Builder()
                .putString(MediaMetadata.METADATA_KEY_TITLE, title.isEmpty() ? "tunebox" : title)
                .putString(MediaMetadata.METADATA_KEY_ARTIST, artist)
                .putLong(MediaMetadata.METADATA_KEY_DURATION, durMs);
        if (cover != null) md.putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, cover);
        session.setMetadata(md.build());
        setState(pos);

        Intent open = new Intent(this, LaunchActivity.class);
        PendingIntent content = PendingIntent.getActivity(this, 0, open, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        Notification.Builder b = new Notification.Builder(this, CHANNEL)
                .setSmallIcon(R.drawable.ic_stat_tunebox)
                .setContentTitle(title.isEmpty() ? "tunebox" : title)
                .setContentText(title.isEmpty() ? "Pick a song to play" : artist)
                .setContentIntent(content)
                .setOngoing(playing)
                .setShowWhen(false)
                .setVisibility(Notification.VISIBILITY_PUBLIC)
                .addAction(action(android.R.drawable.ic_media_previous, "Previous", 2))
                .addAction(action(playing ? android.R.drawable.ic_media_pause : android.R.drawable.ic_media_play, playing ? "Pause" : "Play", 0))
                .addAction(action(android.R.drawable.ic_media_next, "Next", 1))
                .setStyle(new Notification.MediaStyle()
                        .setMediaSession(session.getSessionToken())
                        .setShowActionsInCompactView(0, 1, 2));
        if (cover != null) b.setLargeIcon(cover);
        Notification n = b.build();
        if (Build.VERSION.SDK_INT >= 29) {
            startForeground(ID, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);
        } else {
            startForeground(ID, n);
        }
    }

    /** Swiped away from recent apps: close completely, so the next launch starts fresh. */
    @Override
    public void onTaskRemoved(Intent rootIntent) {
        MainActivity.alive = false;
        stopForeground(true);
        stopSelf();
        android.os.Process.killProcess(android.os.Process.myPid());
    }

    @Override
    public void onDestroy() {
        handler.removeCallbacks(poll);
        if (wakeLock != null && wakeLock.isHeld()) wakeLock.release();
        if (session != null) session.release();
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
