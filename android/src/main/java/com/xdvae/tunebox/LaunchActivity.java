package com.xdvae.tunebox;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;

/**
 * What the app icon opens. Shows the splash, then opens the app's window:
 * the running one if there is one, otherwise a fresh one. If a previous run
 * left its process behind without a window, the process is restarted first
 * (the Rust side can only start once per process).
 */
public class LaunchActivity extends Activity {
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        if (MainActivity.started && !MainActivity.alive) {
            RestartActivity.restart(this);
        } else {
            Intent i = new Intent(this, MainActivity.class);
            i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_REORDER_TO_FRONT);
            startActivity(i);
        }
        finish();
        overridePendingTransition(0, 0);
    }
}
