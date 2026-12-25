package app.polarb.music;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.media.audiofx.BassBoost;
import android.media.audiofx.Equalizer;
import android.media.audiofx.LoudnessEnhancer;
import android.net.Uri;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;

import androidx.annotation.OptIn;
import androidx.media3.common.C;
import androidx.media3.common.MediaItem;
import androidx.media3.common.MediaMetadata;
import androidx.media3.common.PlaybackParameters;
import androidx.media3.common.Player;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.exoplayer.ExoPlayer;
import androidx.media3.session.MediaSession;

import org.json.JSONArray;
import org.json.JSONObject;

/**
 * All ExoPlayer access happens on the Android main thread. Rust calls the
 * static entry points below; poll() only reads volatile cached fields so it is
 * safe to call from the Rust/UI thread.
 */
@OptIn(markerClass = UnstableApi.class)
public final class PlaybackBridge {
    private static final String TAG = "PolarB";

    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static final Object LOCK = new Object();

    private static volatile Context appContext;
    private static volatile ExoPlayer player;
    private static volatile MediaSession session;
    private static volatile PlaybackService service;
    private static final Object PENDING_LOCK = new Object();
    private static JSONObject pendingPlay;

    // Cached state (written on main, read from any thread).
    private static volatile boolean playing = false;
    private static volatile boolean buffering = false;
    private static volatile boolean ended = false;
    private static volatile long positionMs = 0;
    private static volatile long durationMs = 0;
    private static volatile String lastError = "";
    private static volatile float currentGainDb = 0f;
    private static volatile long epoch = 0;

    // Main-thread-only state.
    private static float manualVolume = 1f;
    private static float gainLinear = 1f;
    private static float crossfadeSecs = 4f;
    private static float lastVolumeApplied = -1f;
    private static float currentSpeed = 1f;
    private static float currentPitch = 1f;
    private static boolean endedNotified = false;
    private static float lastFadeFactor = 1f;
    private static Equalizer equalizer;
    private static BassBoost bassBoost;
    private static LoudnessEnhancer enhancer;
    private static int effectsSessionId = 0;
    private static boolean eqEnabled = false;
    private static float eqBass = 0f;
    private static final float[] eqBands = new float[10];

    private PlaybackBridge() {}

    static void log(String message) {
        Log.w(TAG, message == null ? "null" : message);
    }

    static void attach(PlaybackService svc, ExoPlayer p, MediaSession s) {
        service = svc;
        appContext = svc.getApplicationContext();
        player = p;
        session = s;
        effectsSessionId = 0;
        try {
            setupEffects(0f);
        } catch (Throwable t) {
            log("effects attach: " + t);
        }
        MAIN.removeCallbacks(TICK);
        MAIN.post(TICK);
        MAIN.post(PlaybackBridge::applyEqNow);
        MAIN.post(() -> {
            JSONObject t;
            synchronized (PENDING_LOCK) {
                t = pendingPlay;
                pendingPlay = null;
            }
            if (t != null) doPlay(t);
        });
    }

    static void detach(PlaybackService svc) {
        if (service != svc) return;
        MAIN.removeCallbacks(TICK);
        releaseEffects();
        player = null;
        session = null;
        service = null;
        synchronized (PENDING_LOCK) {
            pendingPlay = null;
        }
        playing = false;
        buffering = false;
        ended = false;
        positionMs = 0;
    }

    static void play(Activity activity, JSONObject track) {
        try {
            Context ctx = activity != null ? activity.getApplicationContext() : appContext;
            if (ctx != null) {
                appContext = ctx;
                Intent intent = new Intent(ctx, PlaybackService.class);
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    ctx.startForegroundService(intent);
                } else {
                    ctx.startService(intent);
                }
            }
        } catch (Throwable t) {
            log("start service: " + t);
            NativeBridge.notifyPlaybackError("Could not start playback service: " + t);
            return;
        }
        final JSONObject copy = track;
        MAIN.post(() -> {
            if (player == null) {
                synchronized (PENDING_LOCK) {
                    pendingPlay = copy;
                }
                return;
            }
            doPlay(copy);
        });
    }

    private static void doPlay(JSONObject t) {
        ExoPlayer p = player;
        if (p == null) return;
        try {
            String url = t.optString("url", "");
            String title = t.optString("title", "Unknown title");
            String artist = t.optString("artist", "");
            String album = t.optString("album", "");
            String art = t.optString("artUrl", "");
            long duration = t.optLong("durationMs", 0L);

            currentGainDb = (float) t.optDouble("gainDb", 0.0);
            gainLinear = (float) Math.pow(10.0, Math.max(-24.0, Math.min(12.0, currentGainDb)) / 20.0);
            manualVolume = (float) Math.max(0.0, Math.min(1.0, t.optDouble("volume", manualVolume)));
            currentSpeed = (float) Math.max(0.25, Math.min(4.0, t.optDouble("speed", currentSpeed)));
            currentPitch = (float) Math.max(0.25, Math.min(4.0, t.optDouble("pitch", currentPitch)));

            MediaMetadata.Builder md = new MediaMetadata.Builder()
                    .setTitle(title)
                    .setArtist(artist)
                    .setAlbumTitle(album)
                    .setTrackNumber(0)
                    .setMediaType(MediaMetadata.MEDIA_TYPE_MUSIC)
                    .setIsBrowsable(false)
                    .setIsPlayable(true);
            if (!art.isEmpty()) {
                try {
                    md.setArtworkUri(Uri.parse(art));
                } catch (Throwable ignored) {}
            }

            MediaItem.Builder item = new MediaItem.Builder()
                    .setUri(url)
                    .setMediaMetadata(md.build());
            if (duration > 0) {
                item.setRequestMetadata(new MediaItem.RequestMetadata.Builder().build());
            }

            endedNotified = false;
            lastVolumeApplied = -1f;
            lastFadeFactor = 1f;
            lastError = "";
            ended = false;
            positionMs = 0;
            durationMs = duration;
            epoch++;

            boolean autoplay = t.optBoolean("autoplay", true);
            p.setMediaItem(item.build());
            p.setPlaybackParameters(new PlaybackParameters(currentSpeed, currentPitch));
            setupEffects(currentGainDb);
            applyEqNow();
            applyVolume(p, 0f);
            p.prepare();
            p.setPlayWhenReady(autoplay);
            playing = autoplay;
            buffering = autoplay;
        } catch (Throwable e) {
            log("play: " + e);
            lastError = String.valueOf(e);
            NativeBridge.notifyPlaybackError("Playback failed: " + e);
        }
    }

    private static void withPlayer(java.util.function.Consumer<ExoPlayer> action) {
        MAIN.post(() -> {
            ExoPlayer p = player;
            if (p == null) return;
            try {
                action.accept(p);
            } catch (Throwable t) {
                log("player action: " + t);
            }
        });
    }

    static void pause() {
        withPlayer(p -> p.setPlayWhenReady(false));
    }

    static void resume() {
        withPlayer(p -> {
            if (p.getPlaybackState() == Player.STATE_ENDED) {
                p.seekTo(0);
                lastVolumeApplied = -1f;
                endedNotified = false;
                ended = false;
            }
            p.setPlayWhenReady(true);
        });
    }

    static void restart() {
        withPlayer(p -> {
            p.seekTo(0);
            lastVolumeApplied = -1f;
            endedNotified = false;
            ended = false;
            p.setPlayWhenReady(true);
        });
    }

    static void seek(long ms) {
        withPlayer(p -> {
            long target = Math.max(0, ms);
            long d = p.getDuration();
            if (d != C.TIME_UNSET && d > 0) target = Math.min(target, d);
            p.seekTo(target);
            positionMs = target;
        });
    }

    static void stop() {
        withPlayer(p -> {
            p.setPlayWhenReady(false);
            p.stop();
            playing = false;
            ended = false;
            buffering = false;
        });
    }

    static void setVolume(float volume) {
        manualVolume = Math.max(0f, Math.min(1f, volume));
        MAIN.post(() -> {
            ExoPlayer p = player;
            if (p != null) applyVolume(p, 0f);
        });
    }

    static void setPlaybackParams(float speed, float pitch) {
        currentSpeed = Math.max(0.25f, Math.min(4f, speed));
        currentPitch = Math.max(0.25f, Math.min(4f, pitch));
        withPlayer(p -> p.setPlaybackParameters(new PlaybackParameters(currentSpeed, currentPitch)));
    }

    static void setCrossfade(float secs) {
        crossfadeSecs = Math.max(0f, Math.min(15f, secs));
        MAIN.post(() -> {
            ExoPlayer p = player;
            if (p != null) {
                lastVolumeApplied = -1f;
                applyVolume(p, p.getCurrentPosition());
            }
        });
    }

    static void setEq(JSONObject args) {
        eqEnabled = args.optBoolean("enabled", false);
        eqBass = (float) args.optDouble("bassBoost", 0.0);
        JSONArray arr = args.optJSONArray("bands");
        synchronized (eqBands) {
            java.util.Arrays.fill(eqBands, 0f);
            if (arr != null) {
                for (int i = 0; i < 10 && i < arr.length(); i++) {
                    eqBands[i] = (float) arr.optDouble(i, 0.0);
                }
            }
        }
        MAIN.post(PlaybackBridge::applyEqNow);
    }

    private static void applyEqNow() {
        ExoPlayer p = player;
        if (p == null) return;
        try {
            ensureEffects();
            if (equalizer != null) {
                equalizer.setEnabled(eqEnabled);
                if (eqEnabled) {
                    short[] range = equalizer.getBandLevelRange();
                    short num = equalizer.getNumberOfBands();
                    for (short b = 0; b < num; b++) {
                        int idx = num <= 1 ? 0 : Math.round(b * 9.0f / (num - 1));
                        int levelMb;
                        synchronized (eqBands) {
                            levelMb = Math.round(eqBands[idx] * 100.0f);
                        }
                        levelMb = Math.max(range[0], Math.min(range[1], levelMb));
                        equalizer.setBandLevel(b, (short) levelMb);
                    }
                }
            }
            if (bassBoost != null) {
                boolean on = eqEnabled && eqBass > 0.01f;
                bassBoost.setEnabled(on);
                if (on) bassBoost.setStrength((short) Math.max(0, Math.min(1000, Math.round(eqBass * 10f))));
            }
        } catch (Throwable t) {
            log("eq: " + t);
        }
    }

    private static void setupEffects(float gainDb) {
        ExoPlayer p = player;
        if (p == null) return;
        ensureEffects();
        try {
            if (enhancer != null) {
                if (gainDb > 0.05f) {
                    enhancer.setTargetGain(Math.round(gainDb * 100f));
                    enhancer.setEnabled(true);
                } else {
                    enhancer.setEnabled(false);
                }
            }
        } catch (Throwable t) {
            log("enhancer: " + t);
        }
    }

    private static void ensureEffects() {
        ExoPlayer p = player;
        if (p == null) return;
        int sessionId = p.getAudioSessionId();
        if (sessionId == 0) return;
        if (effectsSessionId == sessionId && (equalizer != null || bassBoost != null || enhancer != null)) return;
        releaseEffects();
        effectsSessionId = sessionId;
        try {
            equalizer = new Equalizer(0, sessionId);
            equalizer.setEnabled(false);
        } catch (Throwable t) {
            log("equalizer: " + t);
        }
        try {
            bassBoost = new BassBoost(0, sessionId);
            bassBoost.setEnabled(false);
        } catch (Throwable t) {
            log("bassboost: " + t);
        }
        try {
            enhancer = new LoudnessEnhancer(sessionId);
            enhancer.setEnabled(false);
        } catch (Throwable t) {
            log("enhancer: " + t);
        }
    }

    private static void releaseEffects() {
        try {
            if (equalizer != null) equalizer.release();
        } catch (Throwable ignored) {}
        try {
            if (bassBoost != null) bassBoost.release();
        } catch (Throwable ignored) {}
        try {
            if (enhancer != null) enhancer.release();
        } catch (Throwable ignored) {}
        equalizer = null;
        bassBoost = null;
        enhancer = null;
        effectsSessionId = 0;
    }

    private static float clamp(float v, float lo, float hi) {
        return Math.max(lo, Math.min(hi, v));
    }

    private static void applyVolume(ExoPlayer p, long pos) {
        long dur = p.getDuration();
        float factor = 1f;
        if (crossfadeSecs > 0.05f && p.getPlayWhenReady() && p.getPlaybackState() == Player.STATE_READY) {
            long total = dur == C.TIME_UNSET ? 0 : dur;
            long fadeOut = (long) (crossfadeSecs * 1000f);
            long fadeIn = Math.min(1500L, fadeOut);
            if (total > fadeOut * 2 && total > 0 && pos > total - fadeOut) {
                factor = clamp((total - pos) / (float) fadeOut, 0f, 1f);
            } else if (pos >= 0 && pos < fadeIn && fadeIn > 0) {
                factor = clamp(pos / (float) fadeIn, 0.05f, 1f);
            }
        }
        float vol = clamp(manualVolume * gainLinear * factor, 0f, 1f);
        if (Math.abs(vol - lastVolumeApplied) > 0.003f) {
            lastVolumeApplied = vol;
            try {
                p.setVolume(vol);
            } catch (Throwable t) {
                log("volume: " + t);
            }
        }
    }

    private static final Runnable TICK = new Runnable() {
        @Override
        public void run() {
            ExoPlayer p = player;
            boolean isPlaying = false;
            if (p != null) {
                try {
                    long pos = p.getCurrentPosition();
                    long dur = p.getDuration();
                    int state = p.getPlaybackState();
                    positionMs = pos;
                    durationMs = dur == C.TIME_UNSET ? 0 : dur;
                    playing = p.isPlaying();
                    buffering = state == Player.STATE_BUFFERING;
                    ended = state == Player.STATE_ENDED;
                    isPlaying = playing;
                    applyVolume(p, pos);
                    if (state == Player.STATE_ENDED && !endedNotified) {
                        endedNotified = true;
                        NativeBridge.notifyPlaybackEnded();
                    }
                } catch (Throwable t) {
                    log("tick: " + t);
                }
            }
            MAIN.postDelayed(this, isPlaying ? 120 : 400);
        }
    };

    static void onPlaybackState(int state) {
        buffering = state == Player.STATE_BUFFERING;
        ended = state == Player.STATE_ENDED;
    }

    static void onIsPlaying(boolean value) {
        playing = value;
    }

    static void onError(String message) {
        lastError = message == null ? "playback error" : message;
        ended = false;
        playing = false;
        NativeBridge.notifyPlaybackError(lastError);
    }

    static void onEnded() {
        ExoPlayer p = player;
        long pos = 0;
        long dur = 0;
        if (p != null) {
            try {
                pos = p.getCurrentPosition();
                dur = p.getDuration();
            } catch (Throwable ignored) {}
        }
        if (pos > 0) positionMs = pos;
        if (dur != C.TIME_UNSET && dur > 0) durationMs = dur;
        ended = true;
        playing = false;
        if (!endedNotified) {
            endedNotified = true;
            NativeBridge.notifyPlaybackEnded();
        }
    }

    /** Non-blocking snapshot for Rust polling; never touches ExoPlayer directly. */
    static JSONObject poll() {
        JSONObject o = new JSONObject();
        try {
            o.put("ready", player != null);
            o.put("playing", playing);
            o.put("buffering", buffering);
            o.put("ended", ended);
            o.put("positionMs", positionMs);
            o.put("durationMs", durationMs);
            o.put("gainDb", currentGainDb);
            o.put("error", lastError == null ? "" : lastError);
            o.put("epoch", epoch);
        } catch (Throwable ignored) {}
        return o;
    }
}
