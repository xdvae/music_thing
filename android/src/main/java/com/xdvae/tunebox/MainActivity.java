package com.xdvae.tunebox;

import android.Manifest;
import android.app.NativeActivity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;

/**
 * The app's window. The Rust side (libtunebox.so, started by NativeActivity)
 * draws everything; this class only gives it a few phone things it can't do
 * itself: open the browser, show the media notification, and receive the
 * notification's buttons.
 */
public class MainActivity extends NativeActivity {
    static {
        // Load the library through Java too, so the native method below resolves.
        System.loadLibrary("tunebox");
    }

    /** 0 = play/pause, 1 = next, 2 = previous. Implemented in src/android.rs. */
    static native void nativeCommand(int cmd);

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        if (Build.VERSION.SDK_INT >= 33
                && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[] {Manifest.permission.POST_NOTIFICATIONS}, 1);
        }
        // Started while the app is on screen, so Android allows it; it keeps
        // the music going when the screen is off or another app is open.
        PlaybackService.start(this);
    }

    @Override
    protected void onDestroy() {
        if (isFinishing()) {
            PlaybackService.stop(this);
        }
        super.onDestroy();
    }

    /** Called from Rust. */
    public void openUrl(final String url) {
        runOnUiThread(() -> {
            try {
                Intent i = new Intent(Intent.ACTION_VIEW, Uri.parse(url));
                i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                startActivity(i);
            } catch (Exception ignored) {
            }
        });
    }

    /** Called from Rust whenever the song or play state changes. */
    public void setNowPlaying(final String title, final String artist, final boolean playing) {
        PlaybackService.update(getApplicationContext(), title, artist, playing);
    }
}
