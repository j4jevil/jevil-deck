// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
package net.jevil.deck;

import android.hardware.Sensor;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.SystemClock;

/**
 * Gestures from the Moto's own sensors (measured 2026-11-26, see sensor_ideas.md): face down/up (Motorola Flatdown),
 * chop-chop, wrist twist, double knock on the surface it lies on (accelerometer), pick-up (Motorola Glance, experimental).
 * Each recognised gesture is handed to the console, which looks up its action. Runs on its own thread: the knock
 * detector reads the accelerometer at full rate (the rate its thresholds were measured at).
 */
final class sensor_hub {
    interface Listener {
        /** A gesture happened: "faceDown", "faceUp", "chop", "twist", "knock", "pickUp". */
        void gesture(String name);
        /** Room light in lux (on change). */
        void light(float lux);
        /** Knock sensitivity 1 (firm knocks only) .. 3 (soft knocks too). */
        int knockSensitivity();
    }

    private static final int TYPE_FLATDOWN = 65538;
    private static final int TYPE_CAMERA_TWIST = 65540;
    private static final int TYPE_CHOP = 65546;
    private static final int TYPE_GLANCE = 65548;
    /** Face down must last this long to count (a quick flip in the hand is not Focus). */
    private static final long FLAT_HOLD_MS = 600;
    private static final long REPEAT_MS = 1500;

    private final SensorManager sm;
    private final Listener out;
    private final Handler h;
    private boolean faceDown, faceDownFired;
    private long lastChop, lastTwist, lastPick;
    /** Any orientation or Motorola gesture event: knocks near it are the phone being handled, not knocked. */
    private volatile long handledAt;

    sensor_hub(SensorManager sm, Listener out) {
        this.sm = sm;
        this.out = out;
        HandlerThread t = new HandlerThread("sensors");
        t.start();
        h = new Handler(t.getLooper());
    }

    /** True while the phone lies face down (Focus): the console ignores waves and keeps the screen off. */
    boolean isFaceDown() { return faceDown; }

    /** True for a moment after the phone was flipped or moved: proximity changes then are not waves. */
    /** The screen was touched: taps shake the phone like knocks, so knocks are ignored around them. */
    void touched() { touchedAt = SystemClock.uptimeMillis(); }
    private volatile long touchedAt;


    void start() {
        for (Sensor s : sm.getSensorList(Sensor.TYPE_ALL)) {
            int type = s.getType();
            if (type == TYPE_FLATDOWN || type == TYPE_CAMERA_TWIST || type == TYPE_CHOP || type == TYPE_GLANCE) {
                sm.registerListener(moto, s, SensorManager.SENSOR_DELAY_NORMAL, h);
            }
        }
        Sensor light = sm.getDefaultSensor(Sensor.TYPE_LIGHT);
        if (light != null) sm.registerListener(new SensorEventListener() {
            @Override public void onSensorChanged(SensorEvent e) { out.light(e.values[0]); }
            @Override public void onAccuracyChanged(Sensor s, int a) {}
        }, light, SensorManager.SENSOR_DELAY_NORMAL, h);
        Sensor acc = sm.getDefaultSensor(Sensor.TYPE_ACCELEROMETER);
        if (acc != null) sm.registerListener(knock, acc, SensorManager.SENSOR_DELAY_FASTEST, h);
    }

    private final Runnable confirmFaceDown = this::confirmFaceDown;

    private void confirmFaceDown() {
        if (faceDown && !faceDownFired) { faceDownFired = true; out.gesture("faceDown"); }
    }

    private final SensorEventListener moto = new SensorEventListener() {
        private boolean flatSeen;

        @Override
        public void onSensorChanged(SensorEvent e) {
            long now = SystemClock.uptimeMillis();
            switch (e.sensor.getType()) {
                case TYPE_FLATDOWN: {
                    boolean down = e.values[0] == 1f;
                    // the first reading after registering is the current state, not a flip
                    if (!flatSeen) { flatSeen = true; faceDown = down; faceDownFired = down; return; }
                    handledAt = now;
                    if (down == faceDown) return;
                    faceDown = down;
                    h.removeCallbacks(confirmFaceDown);
                    if (down) h.postDelayed(confirmFaceDown, FLAT_HOLD_MS);
                    else if (faceDownFired) { faceDownFired = false; out.gesture("faceUp"); }
                    return;
                }
                case TYPE_CHOP:
                    handledAt = now;
                    if (now - lastChop > REPEAT_MS) { lastChop = now; out.gesture("chop"); }
                    return;
                case TYPE_CAMERA_TWIST:
                    handledAt = now;
                    if (now - lastTwist > REPEAT_MS) { lastTwist = now; out.gesture("twist"); }
                    return;
                case TYPE_GLANCE:
                    handledAt = now;
                    // 16 = moved/lifted (1, 2, 4 come with lying flat or being covered)
                    if (e.values[0] == 16f && now - lastPick > 3000) { lastPick = now; out.gesture("pickUp"); }
                    return;
                default:
            }
        }

        @Override
        public void onAccuracyChanged(Sensor s, int a) {}
    };

    /**
     * Double knock on the surface the phone lies on, from the accelerometer at full rate (a sample every ~5 ms).
     * Jolt = change between consecutive samples. Measured on the user's desk (2026-11-27): one knock is a burst of
     * jolts over 60-100 ms; a double knock's bursts start 180-270 ms apart (soft ones peak 1.6-2.1, firm 2.5-5);
     * handling the phone gives continuous jolts for seconds. So: a burst starts when a jolt passes the threshold
     * while the smoothed background is low; a burst longer than 150 ms is handling; two bursts 120-700 ms apart,
     * the first after 700 ms without any, no third within 500 ms, and the phone's tilt unchanged, are a double knock.
     */
    private final SensorEventListener knock = new SensorEventListener() {
        private float px, py, pz, gx, gy, gz;
        private float level; // smoothed jolt, ~100 ms
        private boolean primed;
        private long burstStart, lastAbove, first, second, lastBurst;
        private boolean burstQuiet;
        private final float[] tilt = new float[3];

        @Override
        public void onSensorChanged(SensorEvent e) {
            long now = e.timestamp / 1_000_000;
            float x = e.values[0], y = e.values[1], z = e.values[2];
            if (!primed) { px = x; py = y; pz = z; gx = x; gy = y; gz = z; primed = true; return; }
            float dx = x - px, dy = y - py, dz = z - pz;
            px = x; py = y; pz = z;
            gx += (x - gx) * 0.02f; gy += (y - gy) * 0.02f; gz += (z - gz) * 0.02f;
            float jolt = (float) Math.sqrt(dx * dx + dy * dy + dz * dz);
            int sens = out.knockSensitivity();
            float peak = sens >= 3 ? 0.75f : sens == 2 ? 1.1f : 1.8f;

            if (jolt >= peak) {
                if (burstStart == 0) { burstStart = now; burstQuiet = level < 0.6f; }
                lastAbove = now;
            } else if (burstStart != 0 && now - lastAbove > 100) {
                boolean knockLike = burstQuiet && lastAbove - burstStart <= 150;
                long start = burstStart;
                burstStart = 0;
                // a double knock starts after 700 ms without taps (typing taps all the time)
                boolean fresh = start - lastBurst > 700;
                lastBurst = lastAbove;
                if (!knockLike) { first = 0; second = 0; }
                else if (first == 0 || start - first > 700) {
                    if (fresh) { first = start; second = 0; tilt[0] = gx; tilt[1] = gy; tilt[2] = gz; } else first = 0;
                }
                else if (second == 0 && start - first >= 120) second = start;
                else { first = 0; second = 0; } // a third knock: typing or tapping, not a double knock
            }
            if (second != 0 && burstStart == 0 && now - second >= 500) {
                float moved = Math.abs(gx - tilt[0]) + Math.abs(gy - tilt[1]) + Math.abs(gz - tilt[2]);
                boolean handled = SystemClock.uptimeMillis() - handledAt < 1000 || SystemClock.uptimeMillis() - touchedAt < 1500;
                if (moved < 0.5f && !handled) out.gesture("knock");
                first = 0;
                second = 0;
            }
            level += (jolt - level) * 0.05f;
        }

        @Override
        public void onAccuracyChanged(Sensor s, int a) {}
    };
}
