package com.xdvae.tunebox;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.os.Bundle;
import android.os.Process;

/**
 * Runs in its own small process (see the manifest) and only relaunches the
 * app: the old app process is killed first, so the new launch gets a fresh
 * one. Used when Android reopens the app's window in a process where the
 * app already ran.
 */
public class RestartActivity extends Activity {
    static void restart(Context from) {
        Intent i = new Intent(from, RestartActivity.class);
        i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        i.putExtra("pid", Process.myPid());
        from.startActivity(i);
        PlaybackService.stop(from);
        Process.killProcess(Process.myPid());
        System.exit(0);
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        int old = getIntent().getIntExtra("pid", -1);
        if (old > 0) {
            Process.killProcess(old);
        }
        Intent i = new Intent(this, MainActivity.class);
        i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TASK);
        startActivity(i);
        finish();
        Process.killProcess(Process.myPid());
    }
}
