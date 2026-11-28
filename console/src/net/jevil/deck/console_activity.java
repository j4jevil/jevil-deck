// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
package net.jevil.deck;

import android.app.Activity;
import android.app.KeyguardManager;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.Color;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.PowerManager;
import android.view.MotionEvent;
import android.view.View;
import android.widget.FrameLayout;
import android.hardware.SensorManager;
import android.os.SystemClock;
import android.net.wifi.WifiManager;
import android.util.Base64;
import android.util.Log;
import android.view.WindowInsets;
import android.view.Window;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.net.URL;
import java.security.KeyStore;
import java.security.cert.Certificate;
import java.security.cert.CertificateFactory;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.io.ByteArrayOutputStream;
import android.webkit.JavascriptInterface;
import android.provider.Settings;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import org.json.JSONException;
import org.json.JSONObject;
import android.os.VibrationEffect;
import android.os.Vibrator;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

import javax.net.ssl.HttpsURLConnection;
import javax.net.ssl.SSLContext;
import javax.net.ssl.SSLSocketFactory;
import javax.net.ssl.TrustManagerFactory;

/**
 * The gadget's only screen. The panel is loaded from https://deck.jevil/panel/; every request to that host is
 * forwarded to jevil_deck.exe's LAN port over TLS that trusts only the PC's own certificate, with the pairing
 * token added. Pairing (host, port, token, certificate) arrives once as intent extras over adb.
 */
public final class console_activity extends Activity {
    private static final String HOST = "deck.jevil";
    private static final String PANEL = "https://" + HOST + "/panel/";
    private static final long RETRY_MS = 3000;
    private static final int DISCOVERY_PORT = 8767;

    private final Handler handler = new Handler(Looper.getMainLooper());
    private SharedPreferences prefs;
    private volatile SSLSocketFactory tls;
    private volatile String pcHost;
    private WebView web;
    /** True while the PC is idle or locked and the screen has been let go. */
    private volatile boolean away;
    /** The hub's alert counter (finished Claude turn, long job, approval request); -1 until the first reading. */
    private long lastAlert = -1;
    private long lastTouchAt;
    /** Woken by an alert or a peek while nobody is at the PC: back to sleep after a while unless the screen is touched. */
    private final Runnable backToSleep = new Runnable() {
        @Override public void run() {
            if (!away || dark) return;
            // still being used: look again later, so a deck woken while nobody is at the PC never stays lit for good
            if (SystemClock.uptimeMillis() - lastTouchAt <= 20_000) ui.postDelayed(this, 30_000);
            else sleepScreen();
        }
    };

    private void briefWake(long ms) {
        if (dark) wakeScreen();
        ui.removeCallbacks(backToSleep);
        if (away) ui.postDelayed(backToSleep, ms);
    }
    /** Held for the console's whole life: with the screen off, Android would otherwise cut the network and the PC's return would go unnoticed. */
    private PowerManager.WakeLock cpuLock;
    private WifiManager.WifiLock wifiLock;
    /** True while the screen has been let go (by the PC being away or by a gesture). */
    private boolean dark;
    /** Over the page while away: drifting embers, then plain black (OLED black = pixels off) after EMBER_MS. */
    private ember_view cover;
    private static final long EMBER_MS = 30 * 60_000;
    private final Handler ui = new Handler(Looper.getMainLooper());
    private final Runnable fullyOff = this::fullyOff;
    /** Gestures from the Moto's sensors; their actions are set in config.json (jevil.gestures), cached in prefs. */
    private sensor_hub hub;
    private final ExecutorService net = Executors.newSingleThreadExecutor();
    /** From the presence poll: the desk mic's mute state, and the config version (re-read the gestures when it changes). */
    private volatile boolean micMuted;
    private volatile String cfgVersion = "";
    /** Focus (face down) muted the mic, so face up unmutes it; a mic that was already muted stays muted. */
    private boolean focusMuted;
    /** Night mode (config jevil.night): the room is dark when the light sensor reads at most darkLux for 30 s, light
     *  again at lightLux or more for 3 s; while dark, the screen and the embers use the night brightness. */
    private volatile float roomLux = -1;
    private volatile boolean darkRoom;
    private long darkSince, lightSince;
    private static final String DEFAULT_GESTURES = "{\"faceDown\":{\"on\":true,\"action\":\"focus\"},"
        + "\"chop\":{\"on\":false,\"action\":\"mic\"},\"twist\":{\"on\":true,\"action\":\"nextPage\"},"
        + "\"knock\":{\"on\":true,\"action\":\"playPause\",\"sensitivity\":2},\"pickUp\":{\"on\":false,\"action\":\"wake\"}}";

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        keepWirelessDebugging();
        prefs = getSharedPreferences("pairing", MODE_PRIVATE);
        takePairing(getIntent());
        loadPairing();
        web = new WebView(this);
        web.setBackgroundColor(Color.BLACK);
        WebSettings s = web.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setMediaPlaybackRequiresUserGesture(false);
        web.setWebViewClient(new WebViewClient() {
            @Override
            public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest req) {
                return HOST.equals(req.getUrl().getHost()) ? forward(req) : null;
            }

            @Override
            public void onReceivedHttpError(WebView view, WebResourceRequest req, WebResourceResponse res) {
                if (req.isForMainFrame()) retry();
            }
        });
        cover = new ember_view(this);
        cover.setVisibility(View.GONE);
        FrameLayout root = new FrameLayout(this);
        root.addView(web);
        root.addView(cover);
        setContentView(root);
        web.addJavascriptInterface(new jevil_bridge(), "Jevil");
        web.loadUrl(PANEL);
        setShowWhenLocked(true);
        setTurnScreenOn(true);
        cpuLock = getSystemService(PowerManager.class).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "jevil:presence");
        cpuLock.acquire();
        wifiLock = getSystemService(WifiManager.class).createWifiLock(WifiManager.WIFI_MODE_FULL_LOW_LATENCY, "jevil:presence");
        wifiLock.acquire();
        // a microphone service may only start while the console is in front, so start it here
        startForegroundService(new Intent(this, mic_service.class));
        hub = new sensor_hub(getSystemService(SensorManager.class), new sensor_hub.Listener() {
            @Override public void gesture(String name) { onGesture(name); }
            @Override public void light(float lux) { roomLux = lux; }
            @Override public int knockSensitivity() { JSONObject g = gestureConfig("knock"); return g == null ? 2 : g.optInt("sensitivity", 2); }
        });
        hub.start();
        Thread watcher = new Thread(this::watchPresence, "presence");
        watcher.setDaemon(true);
        watcher.start();
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        // adb: am start ... --ez preview_away true shows the away display until the next presence change
        if (intent.getBooleanExtra("preview_away", false)) { sleepScreen(); return; }
        if (takePairing(intent)) {
            loadPairing();
            web.loadUrl(PANEL);
        }
    }

    /** Stores pairing extras (host, port, token, cert as base64 DER) when present. */
    private boolean takePairing(Intent i) {
        if (i != null && i.hasExtra("idle_off_sec") && i.getStringExtra("token") == null) {
            prefs.edit().putInt("idle_off_sec", i.getIntExtra("idle_off_sec", 300)).apply();
            return false;
        }
        if (i == null || i.getStringExtra("token") == null || i.getStringExtra("cert") == null) return false;
        prefs.edit()
            .putString("host", i.getStringExtra("host"))
            .putInt("port", i.getIntExtra("port", 8766))
            .putString("token", i.getStringExtra("token"))
            .putString("cert", i.getStringExtra("cert"))
            .apply();
        if (i.hasExtra("idle_off_sec")) prefs.edit().putInt("idle_off_sec", i.getIntExtra("idle_off_sec", 300)).apply();
        return true;
    }

    private void loadPairing() {
        pcHost = prefs.getString("host", null);
        String cert = prefs.getString("cert", null);
        tls = null;
        if (cert == null) return;
        try {
            Certificate c = CertificateFactory.getInstance("X.509")
                .generateCertificate(new ByteArrayInputStream(Base64.decode(cert, Base64.DEFAULT)));
            KeyStore ks = KeyStore.getInstance(KeyStore.getDefaultType());
            ks.load(null, null);
            ks.setCertificateEntry("pc", c);
            TrustManagerFactory tmf = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm());
            tmf.init(ks);
            SSLContext ctx = SSLContext.getInstance("TLS");
            ctx.init(null, tmf.getTrustManagers(), null);
            tls = ctx.getSocketFactory();
        } catch (Exception e) {
            tls = null;
        }
    }

    private WebResourceResponse forward(WebResourceRequest req) {
        String token = prefs.getString("token", null);
        if (tls == null || token == null || pcHost == null) return error(503, "Not paired");
        String path = req.getUrl().getEncodedPath() + (req.getUrl().getEncodedQuery() == null ? "" : "?" + req.getUrl().getEncodedQuery());
        try {
            return open(pcHost, path, req, token);
        } catch (IOException first) {
            String found = discover();
            if (found == null || found.equals(pcHost)) return error(502, "PC not reachable");
            pcHost = found;
            prefs.edit().putString("host", found).apply();
            try {
                return open(pcHost, path, req, token);
            } catch (IOException second) {
                return error(502, "PC not reachable");
            }
        }
    }

    private WebResourceResponse open(String host, String path, WebResourceRequest req, String token) throws IOException {
        URL url = new URL("https://" + host + ":" + prefs.getInt("port", 8766) + path);
        HttpsURLConnection c = (HttpsURLConnection) url.openConnection();
        c.setSSLSocketFactory(tls);
        // the certificate is pinned above; its name is not a DNS name
        c.setHostnameVerifier((name, session) -> true);
        c.setConnectTimeout(4000);
        c.setReadTimeout(path.contains("/api/stream") ? 0 : 20000);
        c.setRequestMethod(req.getMethod());
        c.setRequestProperty("X-Jevil-Token", token);
        if ("POST".equals(req.getMethod())) {
            c.setDoOutput(true);
            c.setFixedLengthStreamingMode(0);
            c.getOutputStream().close();
        }
        int code = c.getResponseCode();
        String type = c.getContentType() == null ? "application/octet-stream" : c.getContentType();
        String mime = type.split(";")[0].trim();
        String charset = type.contains("charset=") ? type.substring(type.indexOf("charset=") + 8).trim() : null;
        Map<String, String> headers = new HashMap<>();
        for (Map.Entry<String, List<String>> h : c.getHeaderFields().entrySet()) {
            if (h.getKey() != null && !h.getValue().isEmpty()) headers.put(h.getKey(), h.getValue().get(0));
        }
        InputStream body = code < 400 ? c.getInputStream() : new ByteArrayInputStream(new byte[0]);
        String reason = c.getResponseMessage() == null || c.getResponseMessage().isEmpty() ? "OK" : c.getResponseMessage();
        return new WebResourceResponse(mime, charset, code, reason, headers, body);
    }

    /**
     * Every 2 s: is anyone at the PC? Away (idle past idle_off_sec, default 5 min, or locked) lets the screen go dark
     * and time out; back wakes it. Keeps the OLED from burning in a static page while nobody looks.
     */
    private void watchPresence() {
        while (true) {
            try {
                Thread.sleep(2000);
                checkRoom();
                JSONObject j = fetchState();
                if (j == null) { pcUnreachable(); continue; }
                stateFails = 0;
                // Wi-Fi is up (the PC answered): Android may have switched wireless debugging off at boot after onCreate ran
                if (adbChecks++ % 30 == 0) keepWirelessDebugging();
                JSONObject p = j.optJSONObject("jevil");
                if (p == null) continue;
                boolean nowAway = p.optBoolean("locked") || p.optInt("idleSec") >= prefs.getInt("idle_off_sec", 300);
                JSONObject pm = j.optJSONObject("phoneMic");
                mic_service.wanted = pm != null && pm.optBoolean("wanted");
                micMuted = pm != null && pm.optBoolean("muted");
                long alert = p.optLong("alert", 0);
                if (lastAlert >= 0 && alert > lastAlert && !(hub != null && hub.isFaceDown())) runOnUiThread(() -> briefWake(90_000));
                lastAlert = alert;
                String v = j.optString("cfgVersion");
                if (!v.equals(cfgVersion)) loadGestures(v);
                JSONObject pc = j.optJSONObject("pc");
                if (pc != null) {
                    // busy = CPU at 60 % or a 5 MB/s download counts as flat out
                    float busy = (float) Math.max(pc.optDouble("cpu", 0) / 60.0, pc.optDouble("netDownBps", 0) / 5e6);
                    boolean locked = p.optBoolean("locked");
                    runOnUiThread(() -> cover.setMood(busy, locked));
                }
                if (nowAway != away) {
                    Log.i("jevil", nowAway ? "PC away: screen off" : "PC back: screen on");
                    away = nowAway;
                    // face down (Focus) keeps the screen off whatever the PC does
                    if (!nowAway && hub != null && hub.isFaceDown()) continue;
                    runOnUiThread(nowAway ? this::sleepScreen : this::wakeScreen);
                }
            } catch (InterruptedException e) {
                return;
            } catch (Exception e) {
                pcUnreachable();
                Log.w("jevil", "presence check failed: " + e);
            }
        }
    }

    private int stateFails;
    /** Three missed polls (6 s): the PC is gone, so stop recording for it instead of streaming the mic to nobody. */
    private void pcUnreachable() { if (++stateFails >= 3) mic_service.wanted = false; }

    private JSONObject fetchState() throws Exception { return getJson("/api/state"); }

    private JSONObject getJson(String path) throws Exception {
        String token = prefs.getString("token", null);
        if (tls == null || token == null || pcHost == null) return null;
        HttpsURLConnection c = (HttpsURLConnection) new URL("https://" + pcHost + ":" + prefs.getInt("port", 8766) + path).openConnection();
        c.setSSLSocketFactory(tls);
        c.setHostnameVerifier((name, session) -> true);
        c.setConnectTimeout(3000);
        c.setReadTimeout(3000);
        c.setRequestProperty("X-Jevil-Token", token);
        if (c.getResponseCode() != 200) return null;
        try (InputStream in = c.getInputStream()) {
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] buf = new byte[8192];
            for (int n; (n = in.read(buf)) > 0; ) out.write(buf, 0, n);
            return new JSONObject(out.toString("UTF-8"));
        }
    }

    /** Reads jevil.gestures from the PC's config into prefs (kept for when the PC is off); none there = defaults. */
    private void loadGestures(String version) {
        try {
            JSONObject c = getJson("/api/config");
            if (c == null) return;
            JSONObject jv = c.optJSONObject("config") == null ? null : c.optJSONObject("config").optJSONObject("jevil");
            JSONObject disp = c.optJSONObject("config") == null ? null : c.optJSONObject("config").optJSONObject("display");
            String theme = disp == null ? "" : disp.optString("theme");
            runOnUiThread(() -> cover.setTheme(theme));
            JSONObject g = jv == null ? null : jv.optJSONObject("gestures");
            if (g == null) prefs.edit().remove("gestures").apply(); else prefs.edit().putString("gestures", g.toString()).apply();
            JSONObject n = jv == null ? null : jv.optJSONObject("night");
            if (n == null) prefs.edit().remove("night").apply(); else prefs.edit().putString("night", n.toString()).apply();
            cfgVersion = version;
        } catch (Exception e) {
            Log.w("jevil", "gesture config: " + e);
        }
    }

    private JSONObject gestureConfig(String name) {
        try {
            JSONObject g = new JSONObject(prefs.getString("gestures", DEFAULT_GESTURES)).optJSONObject(name);
            return g != null ? g : new JSONObject(DEFAULT_GESTURES).optJSONObject(name);
        } catch (JSONException e) {
            return null;
        }
    }

    private JSONObject nightConfig() {
        try { return new JSONObject(prefs.getString("night", "{}")); } catch (JSONException e) { return new JSONObject(); }
    }

    /** Every 2 s (presence thread): is the room dark? The light sensor only reports changes, so time is checked here. */
    private void checkRoom() {
        float lux = roomLux;
        if (lux < 0) return;
        JSONObject n = nightConfig();
        long now = SystemClock.uptimeMillis();
        boolean want = darkRoom;
        if (!n.optBoolean("auto", true)) want = false;
        else if (lux <= n.optDouble("darkLux", 1)) {
            lightSince = 0;
            if (darkSince == 0) darkSince = now;
            if (now - darkSince >= 30_000) want = true;
        } else if (lux >= n.optDouble("lightLux", 5)) {
            darkSince = 0;
            if (lightSince == 0) lightSince = now;
            if (now - lightSince >= 3_000) want = false;
        } else { darkSince = 0; lightSince = 0; }
        if (want == darkRoom) return;
        darkRoom = want;
        Log.i("jevil", "room " + (want ? "dark" : "light") + " at " + lux + " lux");
        runOnUiThread(() -> {
            applyBrightness();
            // morning: the night clock was only kept because the room was dark
            if (!darkRoom && dark && cover.isClockOnly()) fullyOff();
        });
    }

    private float nightBrightness() { return (float) nightConfig().optDouble("brightness", 0.05); }

    /** Brightness for the current state: embers (dark) or the page (awake), night-dimmed in a dark room. */
    private void applyBrightness() {
        Window w = getWindow();
        WindowManager.LayoutParams a = w.getAttributes();
        if (dark && a.screenBrightness == 0f) return; // fully off (fullyOff): stays off
        if (dark) a.screenBrightness = darkRoom ? Math.min(0.15f, nightBrightness()) : 0.15f;
        else a.screenBrightness = darkRoom ? nightBrightness() : WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_NONE;
        w.setAttributes(a);
    }

    /** Trackpad gestures, sent as kind 6 with the index here in dx; trackpad.rs keeps the same order. */
    private static final java.util.List<String> PAD_GESTURES = java.util.Arrays.asList(
            "swipe3up", "swipe3down", "swipe3left", "swipe3right", "swipe4up", "swipe4down", "swipe4left", "swipe4right", "tap3", "tap4");

    private final ExecutorService padSend = Executors.newSingleThreadExecutor();
    private DatagramSocket padSock;
    private javax.crypto.Mac padMac;
    private long padCounter;

    /** On padSend's thread only. */
    private void sendPad(int kind, float dx, float dy) {
        try {
            String token = prefs.getString("token", null);
            if (token == null || pcHost == null) return;
            if (padSock == null) {
                padSock = new DatagramSocket();
                padMac = javax.crypto.Mac.getInstance("HmacSHA256");
                padMac.init(new javax.crypto.spec.SecretKeySpec(token.getBytes(StandardCharsets.US_ASCII), "HmacSHA256"));
            }
            padCounter = Math.max(padCounter + 1, System.currentTimeMillis() * 1000);
            java.nio.ByteBuffer b = java.nio.ByteBuffer.allocate(17 + 16);
            b.putLong(padCounter).put((byte) kind);
            b.order(java.nio.ByteOrder.LITTLE_ENDIAN).putFloat(dx).putFloat(dy);
            padMac.update(b.array(), 0, 17);
            System.arraycopy(padMac.doFinal(), 0, b.array(), 17, 16);
            padSock.send(new DatagramPacket(b.array(), 33, InetAddress.getByName(pcHost), 8769));
        } catch (Exception e) {
            Log.w("jevil", "trackpad: " + e);
        }
    }

    /** window.Jevil in the panel: what the page can't do over plain requests (WebView hides request bodies). */
    private final class jevil_bridge {
        /** Saves the whole config on the PC (the settings screen); returns the HTTP status, 0 if the PC is unreachable. */
        @JavascriptInterface
        public int saveConfig(String json) {
            String token = prefs.getString("token", null);
            if (tls == null || token == null || pcHost == null) return 0;
            try {
                HttpsURLConnection c = (HttpsURLConnection) new URL("https://" + pcHost + ":" + prefs.getInt("port", 8766) + "/api/config").openConnection();
                c.setSSLSocketFactory(tls);
                c.setHostnameVerifier((name, session) -> true);
                c.setConnectTimeout(3000);
                c.setReadTimeout(5000);
                c.setRequestMethod("POST");
                c.setRequestProperty("X-Jevil-Token", token);
                c.setRequestProperty("Content-Type", "application/json");
                byte[] body = json.getBytes(StandardCharsets.UTF_8);
                c.setDoOutput(true);
                c.setFixedLengthStreamingMode(body.length);
                try (OutputStream o = c.getOutputStream()) { o.write(body); }
                int code = c.getResponseCode();
                Log.i("jevil", "settings saved -> " + code);
                return code;
            } catch (IOException e) {
                Log.w("jevil", "settings save: " + e);
                return 0;
            }
        }

        /** The trackpad widget: one mouse event to the PC over UDP 8769 (trackpad.rs has the packet layout). */
        @JavascriptInterface
        public void trackpad(String type, float dx, float dy) {
            int kind;
            switch (type) {
                case "move": kind = 0; break;
                case "click": kind = 1; break;
                case "rightClick": kind = 2; break;
                case "mousedown": kind = 3; break;
                case "mouseup": kind = 4; break;
                case "scroll": kind = 5; break;
                case "zoom": kind = 7; break;
                default:
                    if (PAD_GESTURES.indexOf(type) < 0) return;
                    kind = 6;
            }
            final float x = kind == 6 ? PAD_GESTURES.indexOf(type) : dx;
            padSend.execute(() -> sendPad(kind, x, dy));
        }

        /** The panel's vibrations: "pause,on,pause,on..." in ms (Jevil Deck's pattern format). */
        @JavascriptInterface
        public void buzz(String pattern) {
            try {
                String[] p = pattern.split(",");
                long[] ms = new long[p.length];
                for (int i = 0; i < p.length; i++) ms[i] = Long.parseLong(p[i].trim());
                getSystemService(android.os.Vibrator.class).vibrate(android.os.VibrationEffect.createWaveform(ms, -1));
            } catch (RuntimeException e) {
                Log.w("jevil", "buzz: " + e);
            }
        }

        /** Android's own Settings (the quick panel's Phone settings button). */
        @JavascriptInterface
        public void phoneSettings() {
            startActivity(new Intent(Settings.ACTION_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
        }

        /** Puts text from the PC on the Moto's clipboard. */
        @JavascriptInterface
        public void copy(String text) {
            android.content.ClipboardManager cm = getSystemService(android.content.ClipboardManager.class);
            if (cm != null) cm.setPrimaryClip(android.content.ClipData.newPlainText("PC", text));
        }

        /** The Moto's screen to the away display (the quick panel's Screen off button). */
        @JavascriptInterface
        public void screenOff() { runOnUiThread(console_activity.this::sleepScreen); }
    }

    /** Android switches wireless debugging off at every reboot; turn it back on (WRITE_SECURE_SETTINGS, granted once over adb). */
    private int adbChecks;
    private void keepWirelessDebugging() {
        if (Settings.Global.getInt(getContentResolver(), "adb_wifi_enabled", 0) == 1) return;
        Log.i("jevil", "wireless debugging was off; turning it on");
        try { Settings.Global.putInt(getContentResolver(), "adb_wifi_enabled", 1); }
        catch (SecurityException e) { Log.w("jevil", "wireless debugging: permission not granted"); }
    }

    /** A gesture from sensor_hub (its own thread): look up its action, confirm with a short buzz, run it. */
    private void onGesture(String name) {
        JSONObject g = gestureConfig(name.equals("faceUp") ? "faceDown" : name);
        if (g == null || !g.optBoolean("on", false)) { Log.i("jevil", "gesture " + name + " (off)"); return; }
        String action = g.optString("action", "none");
        if (name.equals("faceUp")) action = action.equals("focus") ? "unfocus" : "none";
        if (action.equals("none")) return;
        Log.i("jevil", "gesture " + name + " -> " + action);
        Vibrator vib = getSystemService(Vibrator.class);
        if (vib != null) vib.vibrate(VibrationEffect.createOneShot(30, VibrationEffect.DEFAULT_AMPLITUDE));
        final String a = action;
        runOnUiThread(() -> act(a));
    }

    /** The actions a gesture can have (UI thread). PC actions go through the same API the panel uses. */
    private void act(String action) {
        switch (action) {
            case "focus":
                focusMuted = !micMuted;
                if (focusMuted) post("/api/phone-mic/mute?muted=true");
                post("/api/media/pause");
                sleepScreen();
                fullyOff();
                break;
            case "unfocus":
                if (focusMuted) post("/api/phone-mic/mute?muted=false");
                focusMuted = false;
                wakeScreen();
                break;
            case "mic": post("/api/phone-mic/mute?toggle=1"); break;
            case "playPause": post("/api/media/playpause"); break;
            case "next": post("/api/media/next"); break;
            case "prev": post("/api/media/prev"); break;
            case "outputAuto": post("/api/jevil/output?to=auto"); break;
            case "outputHeadset": post("/api/jevil/output?to=headset"); break;
            case "outputTv": post("/api/jevil/output?to=tv"); break;
            case "pauseRules": post("/api/rules/pause?minutes=60"); break;
            case "lock": post("/api/jevil/pc?do=lock"); break;
            case "clip": post("/api/jevil/type?k=alt%2Bf10"); break;
            case "monitorOff": post("/api/jevil/pc?do=monitorOff"); break;
            case "phoneSettings": startActivity(new Intent(Settings.ACTION_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)); break;
            case "customize": if (dark) wakeScreen(); web.evaluateJavascript("window.jevilSettings && jevilSettings()", null); break;
            case "wake": if (dark) wakeScreen(); break;
            case "peek": briefWake(30_000); web.evaluateJavascript("window.jevilPeek && jevilPeek()", null); break;
            case "sleep": if (!dark) sleepScreen(); break;
            case "screen": if (dark) wakeScreen(); else sleepScreen(); break;
            case "nextPage": if (!dark) web.evaluateJavascript("window.jevilPage && jevilPage(1)", null); break;
            case "prevPage": if (!dark) web.evaluateJavascript("window.jevilPage && jevilPage(-1)", null); break;
            default:
                if (action.startsWith("key:")) post("/api/jevil/key?k=" + action.substring(4));
                else Log.w("jevil", "unknown action " + action);
        }
    }

    private void post(String path) {
        net.execute(() -> {
            String token = prefs.getString("token", null);
            if (tls == null || token == null || pcHost == null) return;
            try {
                HttpsURLConnection c = (HttpsURLConnection) new URL("https://" + pcHost + ":" + prefs.getInt("port", 8766) + path).openConnection();
                c.setSSLSocketFactory(tls);
                c.setHostnameVerifier((name, session) -> true);
                c.setConnectTimeout(3000);
                c.setReadTimeout(5000);
                c.setRequestMethod("POST");
                c.setRequestProperty("X-Jevil-Token", token);
                c.setDoOutput(true);
                c.setFixedLengthStreamingMode(0);
                c.getOutputStream().close();
                Log.i("jevil", "action POST " + path + " -> " + c.getResponseCode());
                c.disconnect();
            } catch (IOException e) {
                Log.w("jevil", "action POST " + path + ": " + e);
            }
        });
    }

    /** Away: embers over a paused page, the screen kept on at low brightness; fully off after EMBER_MS. */
    /** Double tap: on the dark screen it wakes the deck; on an empty spot of the page (not a button or control) it
     *  puts it to sleep. While dark, touches never reach the hidden page. */
    private long lastDown;
    private float lastX, lastY;
    private boolean swallow;

    @Override
    public boolean dispatchTouchEvent(MotionEvent e) {
        if (hub != null) hub.touched();
        lastTouchAt = SystemClock.uptimeMillis();
        if (e.getActionMasked() == MotionEvent.ACTION_DOWN) {
            long now = SystemClock.uptimeMillis();
            boolean twice = now - lastDown < 350 && Math.hypot(e.getX() - lastX, e.getY() - lastY) < 120;
            lastDown = twice ? 0 : now;
            lastX = e.getX();
            lastY = e.getY();
            if (twice) {
                if (dark) { wakeScreen(); swallow = true; }
                else {
                    float d = getResources().getDisplayMetrics().density;
                    web.evaluateJavascript("window.jevilEmptyAt && window.jevilEmptyAt(" + e.getX() / d + "," + e.getY() / d + ")",
                        r -> { if ("true".equals(r) && !dark) sleepScreen(); });
                }
            }
        }
        if (swallow) {
            // the tap that woke the deck must not also press what is under it
            int a = e.getActionMasked();
            if (a == MotionEvent.ACTION_UP || a == MotionEvent.ACTION_CANCEL) swallow = false;
            return true;
        }
        if (dark) return true;
        return super.dispatchTouchEvent(e);
    }

    private void sleepScreen() {
        if (dark) return; // already embers, night clock or off: going dark again would relight a screen that is off
        dark = true;
        // stop the page entirely behind the embers: no drawing, no JS timers
        web.onPause();
        web.pauseTimers();
        web.setVisibility(View.INVISIBLE);
        cover.setVisibility(View.VISIBLE);
        cover.start();
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        applyBrightness();
        ui.removeCallbacks(fullyOff);
        ui.postDelayed(fullyOff, EMBER_MS);
        post("/api/deck/report?display=embers");
    }

    private void fullyOff() {
        if (!dark) return;
        // in a dark room the night clock stays, dim; otherwise the screen goes fully off
        if (darkRoom) { cover.clockOnly(); applyBrightness(); post("/api/deck/report?display=nightclock"); return; }
        cover.stop();
        Window w = getWindow();
        w.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        WindowManager.LayoutParams a = w.getAttributes();
        a.screenBrightness = 0f;
        w.setAttributes(a);
        post("/api/deck/report?display=off");
    }

    private void wakeScreen() {
        dark = false;
        ui.removeCallbacks(fullyOff);
        // woken while nobody is at the PC (face up, double tap, a gesture): sleep again once it is left alone
        ui.removeCallbacks(backToSleep);
        if (away) ui.postDelayed(backToSleep, 90_000);
        cover.stop();
        cover.setVisibility(View.GONE);
        web.setVisibility(View.VISIBLE);
        web.resumeTimers();
        web.onResume();
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        applyBrightness();
        // targetSdk 33 keeps ACQUIRE_CAUSES_WAKEUP working: it switches a dozing screen back on from the background
        PowerManager pm = getSystemService(PowerManager.class);
        @SuppressWarnings("deprecation")
        PowerManager.WakeLock lock = pm.newWakeLock(PowerManager.SCREEN_BRIGHT_WAKE_LOCK | PowerManager.ACQUIRE_CAUSES_WAKEUP, "jevil:wake");
        lock.acquire(3000);
        Log.i("jevil", "wake requested");
        post("/api/deck/report?display=awake");
        dismissLock();
        startActivity(new Intent(this, console_activity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_REORDER_TO_FRONT));
    }

    /** The system lock screen is portrait-only and covers the console after a full sleep; a desk gadget has no use for it. */
    private void dismissLock() {
        getSystemService(KeyguardManager.class).requestDismissKeyguard(this, null);
    }

    /** Broadcasts "jevil-deck?" on the LAN; the PC answers from its current address. */
    private String discover() {
        try (DatagramSocket s = new DatagramSocket()) {
            s.setBroadcast(true);
            s.setSoTimeout(1500);
            byte[] ask = "jevil-deck?".getBytes();
            s.send(new DatagramPacket(ask, ask.length, InetAddress.getByName("255.255.255.255"), DISCOVERY_PORT));
            byte[] buf = new byte[32];
            DatagramPacket answer = new DatagramPacket(buf, buf.length);
            s.receive(answer);
            return "jevil-deck!".equals(new String(buf, 0, answer.getLength())) ? answer.getAddress().getHostAddress() : null;
        } catch (IOException e) {
            return null;
        }
    }

    private static WebResourceResponse error(int code, String reason) {
        return new WebResourceResponse("text/plain", "utf-8", code, reason, new HashMap<>(), new ByteArrayInputStream(new byte[0]));
    }

    private void retry() {
        handler.removeCallbacksAndMessages(null);
        handler.postDelayed(() -> web.loadUrl(PANEL), RETRY_MS);
    }

    @Override
    protected void onResume() {
        super.onResume();
        dismissLock();
        WindowInsetsController c = getWindow().getInsetsController();
        if (c != null) {
            c.hide(WindowInsets.Type.statusBars() | WindowInsets.Type.navigationBars());
            c.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
        }
    }

    @Override
    @SuppressWarnings("MissingSuperCall")
    public void onBackPressed() {
        // a console has nowhere to go back to; Back only closes the panel's quick panel or settings
        web.evaluateJavascript("window.jevilBack && window.jevilBack()", null);
    }
}
