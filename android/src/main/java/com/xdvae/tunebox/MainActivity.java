package com.xdvae.tunebox;

import android.Manifest;
import android.app.NativeActivity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.graphics.Insets;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Process;
import android.view.WindowInsets;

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

    /** Status bar / navigation bar / keyboard sizes in pixels, for the layout. */
    static native void nativeInsets(int top, int bottom, int keyboard);

    /** A Spotify export the user picked: its name and text. */
    static native void nativePickedFile(String name, String text);

    private static final int PICK_FILE = 7;

    /** The Rust side can start only once per process. */
    private static boolean started = false;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        if (started) {
            // The process outlived the app's window (the music service kept
            // it alive). Start over in a fresh process instead of a blank screen.
            RestartActivity.restart(this);
            return;
        }
        started = true;
        super.onCreate(savedInstanceState);

        // Draw behind see-through system bars; the app keeps its content
        // clear of them using the sizes passed to nativeInsets.
        getWindow().setStatusBarColor(Color.TRANSPARENT);
        getWindow().setNavigationBarColor(Color.TRANSPARENT);
        getWindow().getDecorView().setOnApplyWindowInsetsListener((v, insets) -> {
            int top, bottom, keyboard = 0;
            if (Build.VERSION.SDK_INT >= 30) {
                Insets bars = insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
                top = bars.top;
                bottom = bars.bottom;
                keyboard = insets.getInsets(WindowInsets.Type.ime()).bottom;
            } else {
                top = insets.getSystemWindowInsetTop();
                bottom = insets.getSystemWindowInsetBottom();
            }
            nativeInsets(top, bottom, keyboard);
            return v.onApplyWindowInsets(insets);
        });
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
        boolean finishing = isFinishing();
        if (finishing) {
            PlaybackService.stop(this);
        }
        super.onDestroy();
        if (finishing) {
            // The app was closed for good: end the process so the next
            // launch starts clean.
            Process.killProcess(Process.myPid());
        }
    }

    /** Called from Rust: let the user choose a Spotify export file. */
    public void pickImportFile() {
        runOnUiThread(() -> {
            try {
                Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT);
                i.addCategory(Intent.CATEGORY_OPENABLE);
                i.setType("*/*");
                i.putExtra(Intent.EXTRA_MIME_TYPES, new String[] {"application/json", "text/csv", "text/comma-separated-values", "text/plain", "application/octet-stream"});
                startActivityForResult(i, PICK_FILE);
            } catch (Exception ignored) {
            }
        });
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode != PICK_FILE || resultCode != RESULT_OK || data == null || data.getData() == null) {
            return;
        }
        final Uri uri = data.getData();
        new Thread(() -> {
            String name = uri.getLastPathSegment() == null ? "import" : uri.getLastPathSegment();
            try (java.io.InputStream in = getContentResolver().openInputStream(uri)) {
                if (in == null) return;
                java.io.ByteArrayOutputStream out = new java.io.ByteArrayOutputStream();
                byte[] buf = new byte[65536];
                int n;
                while ((n = in.read(buf)) > 0 && out.size() < 50 * 1024 * 1024) {
                    out.write(buf, 0, n);
                }
                nativePickedFile(name, out.toString("UTF-8"));
            } catch (Exception ignored) {
            }
        }).start();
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
