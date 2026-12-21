package com.xdvae.tunebox;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.Process;

/**
 * Runs in its own small process (see the manifest): ends the old app process,
 * then opens the app again so it starts in a fresh one.
 */
public class RestartActivity extends Activity {
    static void restart(Context from) {
        PlaybackService.stop(from);
        Intent i = new Intent(from, RestartActivity.class);
        i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        i.putExtra("pid", Process.myPid());
        from.startActivity(i);
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        int old = getIntent().getIntExtra("pid", -1);
        if (old > 0 && old != Process.myPid()) {
            Process.killProcess(old);
        }
        new Handler(Looper.getMainLooper()).postDelayed(() -> {
            Intent i = new Intent(this, LaunchActivity.class);
            i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TASK);
            startActivity(i);
            finish();
            overridePendingTransition(0, 0);
            Process.killProcess(Process.myPid());
        }, 250);
    }
}
