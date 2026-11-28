// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
package net.jevil.deck;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.view.View;

import android.graphics.Typeface;

import java.text.SimpleDateFormat;
import java.util.Date;
import java.util.Locale;
import java.util.Random;

/**
 * What the console shows while nobody is at the PC: a few orange embers drifting up through black. On the OLED
 * nearly every pixel stays off, it redraws at 15 fps, and nothing stays in one place, so nothing burns in.
 * stopped() leaves plain black (the screen then times out fully).
 * setMood() shows the PC's state: more and faster embers when it is busy (CPU or a download), fewer and slower
 * (at half the frame rate) when idle, and cool blue-white instead of orange while it is locked.
 * A dim clock floats among them; it moves a little every minute so no pixel stays lit. clockOnly() keeps just the
 * clock (redrawn every 20 s) for the night, instead of a black screen.
 */
public final class ember_view extends View {
    private static final int COUNT = 34;
    private static final long BUSY_FRAME_MS = 66, IDLE_FRAME_MS = 125;
    private static final int[] COLD = {0xFF7FB0FF, 0xFFD6E6FF};
    /** The embers' and night clock's colours: the deck theme's (Ember orange, or Halo ice and lavender). */
    private int[] WARM = {0xFFFF7A1A, 0xFFFFB020};

    public void setTheme(String theme) { WARM = "halo".equals(theme) ? new int[] {0xFF9CC8FF, 0xFFC4B5FD} : "phosphor".equals(theme) ? new int[] {0xFF39FF6A, 0xFFB6FF3B} : "paper".equals(theme) ? new int[] {0xFFE8DCCB, 0xFFE0643F} : "steam".equals(theme) ? new int[] {0xFFC9A14A, 0xFFB87333} : "sketch".equals(theme) ? new int[] {0xFFE8E4DA, 0xFFF2D14B} : new int[] {0xFFFF7A1A, 0xFFFFB020}; }
    /** 0 = idle, 1 = flat out; eased towards target so changes drift in rather than jump */
    private float activity, target;
    private boolean locked;
    private final float[] x = new float[COUNT], y = new float[COUNT], speed = new float[COUNT], size = new float[COUNT], phase = new float[COUNT];
    private final int[] tint = new int[COUNT];
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Random rnd = new Random();
    private final float dp;
    private boolean running, clockOnly;
    private final Paint clockPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final SimpleDateFormat hm = new SimpleDateFormat("HH:mm", Locale.getDefault());
    private long clockMinute = -1;
    private float clockDx, clockDy;
    private long last;

    public ember_view(Context c) {
        super(c);
        dp = c.getResources().getDisplayMetrics().density;
        setBackgroundColor(Color.BLACK);
        clockPaint.setTypeface(Typeface.create("sans-serif-light", Typeface.NORMAL));
        clockPaint.setTextAlign(Paint.Align.CENTER);
    }

    private void drawClock(Canvas c, long now) {
        long minute = now / 60_000;
        if (minute != clockMinute) { // a new spot each minute, within a small box around the centre
            clockMinute = minute;
            clockDx = (rnd.nextFloat() - 0.5f) * getWidth() * 0.3f;
            clockDy = (rnd.nextFloat() - 0.5f) * getHeight() * 0.3f;
        }
        clockPaint.setTextSize(getHeight() * 0.22f);
        clockPaint.setColor(locked ? COLD[0] : WARM[0]);
        clockPaint.setAlpha(clockOnly ? 150 : 90);
        c.drawText(hm.format(new Date(now)), getWidth() / 2f + clockDx, getHeight() / 2f + clockDy + clockPaint.getTextSize() * 0.35f, clockPaint);
    }

    /** Just the clock, redrawn every 20 s (the embers stop). */
    public boolean isClockOnly() { return clockOnly; }

    public void clockOnly() {
        clockOnly = true;
        running = true;
        invalidate();
    }

    private void spawn(int i, boolean anywhere) {
        int w = Math.max(getWidth(), 1), h = Math.max(getHeight(), 1);
        x[i] = rnd.nextFloat() * w;
        y[i] = anywhere ? rnd.nextFloat() * h : h + rnd.nextFloat() * h * 0.2f;
        speed[i] = (6 + rnd.nextFloat() * 18) * dp; // px per second
        size[i] = (0.8f + rnd.nextFloat() * 1.8f) * dp;
        phase[i] = rnd.nextFloat() * 6.28f;
        tint[i] = rnd.nextInt(4) == 0 ? 1 : 0;
    }

    public void start() {
        running = true;
        clockOnly = false;
        last = 0;
        invalidate();
    }

    public void setMood(float busy, boolean isLocked) {
        target = Math.max(0f, Math.min(1f, busy));
        locked = isLocked;
    }

    public void stop() {
        running = false;
        clockOnly = false;
        invalidate();
    }

    @Override
    protected void onSizeChanged(int w, int h, int ow, int oh) {
        for (int i = 0; i < COUNT; i++) spawn(i, true);
    }

    @Override
    protected void onDraw(Canvas c) {
        if (!running || getVisibility() != VISIBLE) return;
        long now = System.currentTimeMillis();
        if (clockOnly) { drawClock(c, now); postInvalidateDelayed(20_000); return; }
        float dt = last == 0 ? 0 : Math.min((now - last) / 1000f, 0.2f);
        last = now;
        float t = now / 1000f;
        activity += (target - activity) * Math.min(1f, dt * 0.5f);
        int shown = 8 + Math.round(activity * (COUNT - 8));
        float pace = 0.6f + activity * 1.6f;
        int[] palette = locked ? COLD : WARM;
        for (int i = 0; i < shown; i++) {
            y[i] -= speed[i] * pace * dt;
            if (y[i] < -10 * dp) spawn(i, false);
            float sway = (float) Math.sin(t * 0.7f + phase[i]) * 6 * dp;
            // fade in from the bottom, out towards the top, with a slow flicker
            float life = Math.max(0f, Math.min(1f, y[i] / getHeight()));
            float flicker = 0.65f + 0.35f * (float) Math.sin(t * 3.1f + phase[i] * 2);
            int a = (int) (255 * life * flicker);
            paint.setColor(palette[tint[i]]);
            paint.setAlpha(a / 6);
            c.drawCircle(x[i] + sway, y[i], size[i] * 3.2f, paint); // soft glow
            paint.setAlpha(a);
            c.drawCircle(x[i] + sway, y[i], size[i], paint);
        }
        drawClock(c, now);
        postInvalidateDelayed(activity < 0.15f ? IDLE_FRAME_MS : BUSY_FRAME_MS);
    }
}