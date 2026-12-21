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
import android.os.Handler;
import android.os.Looper;
import android.provider.Settings;
import android.view.HapticFeedbackConstants;
import android.view.WindowInsets;

/**
 * The app's window. The Rust side (libtunebox.so, started by NativeActivity)
 * draws everything. This class gives it a few phone things: it reads small
 * requests from Rust a few times a second (open a link, pick a file, install
 * an update, a haptic tick, go to the background) and passes on the screen
 * insets and picked files.
 */
public class MainActivity extends NativeActivity {
    static {
        System.loadLibrary("tunebox");
    }

    /** 0 play/pause, 1 next, 2 previous, 3 seek to `arg` ms, 4 play, 5 pause. */
    static native void nativeCommand(int cmd, long arg);
    /** Status bar / navigation bar / keyboard sizes in pixels. */
    static native void nativeInsets(int top, int bottom, int keyboard);
    /** A file the user picked for importing: its name and text. */
    static native void nativePickedFile(String name, String text);
    /** Requests from Rust, one per line ("url\t…", "pick", "back", "install\t…", "haptic\t…"). */
    static native String nativeTakeRequests();
    /** What's playing, for the notification (see PlaybackService). */
    static native String nativeState();
    /** Save settings, library and the song position right now. */
    static native void nativeSave();
    /** Waits up to a second for a vibration to play ("tap", "tick", "strong" or ""). */
    static native String nativeWaitHaptic();

    private static final int PICK_FILE = 7;

    /** The Rust side can start only once per process. */
    static boolean started = false;
    /** This window is open right now. */
    static boolean alive = false;

    private final Handler handler = new Handler(Looper.getMainLooper());
    private final Runnable poll = new Runnable() {
        @Override
        public void run() {
            try {
                String reqs = nativeTakeRequests();
                if (reqs != null && !reqs.isEmpty()) {
                    for (String line : reqs.split("\n")) {
                        handle(line);
                    }
                }
            } catch (Throwable ignored) {
            }
            handler.postDelayed(this, 120);
        }
    };

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        if (started) {
            // A leftover process from an earlier run: start fresh instead
            // of showing a blank screen.
            RestartActivity.restart(this);
            super.onCreate(savedInstanceState);
            finish();
            return;
        }
        started = true;
        alive = true;
        super.onCreate(savedInstanceState);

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
        PlaybackService.start(this);
        showCover();
        handler.post(poll);
        startHaptics();
    }

    @Override
    protected void onStop() {
        super.onStop();
        // going to the background: keep where the song was, in case Android
        // or the user closes the app from here
        try {
            nativeSave();
        } catch (Throwable ignored) {
        }
    }

    @Override
    protected void onDestroy() {
        handler.removeCallbacks(poll);
        hideCover();
        alive = false;
        // The Rust side can't start again in this process, and Android's
        // native glue would wait forever for it to stop. So once this
        // window goes, the whole app goes: save, stop the music, end the
        // process — before the native side is asked to shut down.
        closeApp(this);
        super.onDestroy();
    }

    /** Save, stop playback and end the process (closed from recents, etc). */
    static void closeApp(android.content.Context c) {
        try {
            if (started) nativeSave();
        } catch (Throwable ignored) {
        }
        PlaybackService.stop(c);
        android.os.Process.killProcess(android.os.Process.myPid());
    }

    /**
     * The splash picture in a window of its own, over the app's drawing
     * surface, until the app has drawn its first frame (the same picture).
     * Without it the surface shows black for a moment while it starts.
     */
    private android.app.Dialog cover;

    private void showCover() {
        try {
            android.app.Dialog d = new android.app.Dialog(this, android.R.style.Theme_Material_NoActionBar_Fullscreen);
            android.widget.FrameLayout root = new android.widget.FrameLayout(this);
            root.setBackgroundColor(0xFF141414);
            android.widget.ImageView logo = new android.widget.ImageView(this);
            logo.setImageResource(R.drawable.splash_logo);
            int px = (int) (240 * getResources().getDisplayMetrics().density);
            root.addView(logo, new android.widget.FrameLayout.LayoutParams(px, px, android.view.Gravity.CENTER));
            d.setContentView(root);
            android.view.Window w = d.getWindow();
            if (w != null) {
                w.setLayout(android.view.ViewGroup.LayoutParams.MATCH_PARENT, android.view.ViewGroup.LayoutParams.MATCH_PARENT);
                w.setWindowAnimations(0);
                w.setDimAmount(0f);
                w.addFlags(android.view.WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS
                        | android.view.WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE);
                w.setStatusBarColor(Color.TRANSPARENT);
                w.setNavigationBarColor(Color.TRANSPARENT);
                if (Build.VERSION.SDK_INT >= 28) {
                    android.view.WindowManager.LayoutParams lp = w.getAttributes();
                    lp.layoutInDisplayCutoutMode = android.view.WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
                    w.setAttributes(lp);
                }
                if (Build.VERSION.SDK_INT >= 30) w.setDecorFitsSystemWindows(false);
            }
            d.setCancelable(false);
            d.show();
            cover = d;
            // never leave it up if something goes wrong
            handler.postDelayed(this::hideCover, 5000);
        } catch (Throwable ignored) {
        }
    }

    private void hideCover() {
        if (cover != null) {
            try {
                cover.dismiss();
            } catch (Throwable ignored) {
            }
            cover = null;
        }
    }

    /** Plays the app's vibrations as soon as they're asked for. */
    private void startHaptics() {
        final android.os.Vibrator vib;
        if (Build.VERSION.SDK_INT >= 31) {
            android.os.VibratorManager vm = getSystemService(android.os.VibratorManager.class);
            vib = vm == null ? null : vm.getDefaultVibrator();
        } else {
            vib = (android.os.Vibrator) getSystemService(VIBRATOR_SERVICE);
        }
        if (vib == null || !vib.hasVibrator()) return;
        Thread t = new Thread(() -> {
            while (alive) {
                String k;
                try {
                    k = nativeWaitHaptic();
                } catch (Throwable e) {
                    return;
                }
                if (k == null || k.isEmpty()) continue;
                try {
                    android.os.VibrationEffect fx;
                    if (Build.VERSION.SDK_INT >= 29) {
                        int id = "strong".equals(k) ? android.os.VibrationEffect.EFFECT_HEAVY_CLICK
                                : "tick".equals(k) ? android.os.VibrationEffect.EFFECT_TICK
                                : android.os.VibrationEffect.EFFECT_CLICK;
                        fx = android.os.VibrationEffect.createPredefined(id);
                    } else {
                        long ms = "strong".equals(k) ? 30 : "tick".equals(k) ? 8 : 14;
                        fx = android.os.VibrationEffect.createOneShot(ms, "strong".equals(k) ? 255 : 160);
                    }
                    vib.vibrate(fx);
                } catch (Throwable ignored) {
                }
            }
        }, "tunebox-haptics");
        t.setDaemon(true);
        t.start();
    }

    private void handle(String line) {
        String[] p = line.split("\t", 2);
        String arg = p.length > 1 ? p[1] : "";
        switch (p[0]) {
            case "url":
                try {
                    startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(arg)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
                } catch (Exception ignored) {
                }
                break;
            case "pick":
                try {
                    Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT);
                    i.addCategory(Intent.CATEGORY_OPENABLE);
                    i.setType("*/*");
                    startActivityForResult(i, PICK_FILE);
                } catch (Exception ignored) {
                }
                break;
            case "back":
                moveTaskToBack(true);
                break;
            case "install":
                install(arg);
                break;
            case "ready":
                hideCover();
                break;
            case "haptic":
                int kind = "strong".equals(arg) ? HapticFeedbackConstants.CONTEXT_CLICK
                        : "tick".equals(arg) ? HapticFeedbackConstants.CLOCK_TICK
                        : HapticFeedbackConstants.KEYBOARD_TAP;
                getWindow().getDecorView().performHapticFeedback(kind);
                break;
            default:
                break;
        }
    }

    /** Open Android's installer for a downloaded update. */
    private void install(String name) {
        try {
            if (!getPackageManager().canRequestPackageInstalls()) {
                // first time: Android asks the user to allow updates from tunebox
                startActivity(new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + getPackageName())));
                return;
            }
            Uri uri = Uri.parse("content://" + ApkProvider.AUTHORITY + "/" + name);
            Intent i = new Intent(Intent.ACTION_VIEW);
            i.setDataAndType(uri, "application/vnd.android.package-archive");
            i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK);
            startActivity(i);
        } catch (Exception ignored) {
        }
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
}
