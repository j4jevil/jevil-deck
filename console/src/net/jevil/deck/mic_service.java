// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
package net.jevil.deck;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.Service;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.ServiceInfo;
import android.media.AudioFormat;
import android.media.AudioRecord;
import android.media.MediaRecorder;
import android.os.IBinder;
import android.util.Log;

import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;

import javax.crypto.Mac;
import javax.crypto.spec.SecretKeySpec;

/**
 * The gadget's microphone for the PC, recording only while an app on the PC listens (see wanted): 48 kHz mono 16-bit PCM from the voice-communication source (echo cancelling
 * and noise suppression on), sent in signed 10 ms UDP packets to jevil_deck, which plays it into Sonar's Microphone.
 * A foreground service so capture continues while the screen is off. UDP: a lost packet is concealed by the PC, never waited for.
 */
public final class mic_service extends Service {
    private static final int RATE = 48000;
    private static final int FRAME = RATE / 100; // 10 ms
    /** jevil_deck's mic port; a packet is [session][seq][10 ms of PCM][first 16 bytes of HMAC-SHA256 with the pairing token]. */
    private static final int PORT = 8768;
    private static final int BODY = 8 + FRAME * 2;
    private volatile boolean running = true;
    /** Set by the console's presence poll from the PC's phoneMic.wanted: record only while an app on the PC listens. */
    static volatile boolean wanted;
    /** onStartCommand runs on every startForegroundService call (each console start); only the first starts the worker. */
    private Thread worker;

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        NotificationManager nm = getSystemService(NotificationManager.class);
        nm.createNotificationChannel(new NotificationChannel("mic", "Microphone", NotificationManager.IMPORTANCE_MIN));
        Notification n = new Notification.Builder(this, "mic").setContentTitle("Jevil Deck microphone").setSmallIcon(android.R.drawable.ic_btn_speak_now).build();
        startForeground(1, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE);
        if (worker == null) {
            worker = new Thread(this::run, "mic");
            worker.setDaemon(true);
            worker.start();
        }
        return START_STICKY;
    }

    private void run() {
        int min = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT);
        byte[] pkt = new byte[BODY + 16];
        ByteBuffer head = ByteBuffer.wrap(pkt); // big-endian: session, seq
        while (running) {
            if (!wanted) {
                try { Thread.sleep(500); } catch (InterruptedException e) { return; }
                continue;
            }
            AudioRecord rec = null;
            try (DatagramSocket sock = new DatagramSocket()) {
                SharedPreferences p = getSharedPreferences("pairing", MODE_PRIVATE);
                String host = p.getString("host", null), token = p.getString("token", null);
                if (host == null || token == null) { Thread.sleep(2000); continue; }
                InetAddress pc = InetAddress.getByName(host);
                Mac mac = Mac.getInstance("HmacSHA256");
                mac.init(new SecretKeySpec(token.getBytes(StandardCharsets.US_ASCII), "HmacSHA256"));
                int session = (int) (System.currentTimeMillis() / 1000);
                int seq = 0;
                rec = new AudioRecord(MediaRecorder.AudioSource.VOICE_COMMUNICATION, RATE, AudioFormat.CHANNEL_IN_MONO,
                    AudioFormat.ENCODING_PCM_16BIT, Math.max(min, FRAME * 8));
                rec.startRecording();
                Log.i("jevil", "mic streaming to " + host + " (udp)");
                while (running && wanted) {
                    int n = rec.read(pkt, 8, FRAME * 2);
                    if (n <= 0) break;
                    if (n < FRAME * 2) continue;
                    head.putInt(0, session);
                    head.putInt(4, seq++);
                    mac.update(pkt, 0, BODY);
                    System.arraycopy(mac.doFinal(), 0, pkt, BODY, 16);
                    sock.send(new DatagramPacket(pkt, pkt.length, pc, PORT));
                }
            } catch (Exception e) {
                Log.w("jevil", "mic link: " + e);
            } finally {
                if (rec != null) rec.release();
            }
            if (wanted) try { Thread.sleep(2000); } catch (InterruptedException e) { return; }
        }
    }

    @Override
    public void onDestroy() {
        running = false;
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
