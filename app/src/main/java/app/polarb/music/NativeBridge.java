package app.polarb.music;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.ContentResolver;
import android.content.ContentUris;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.graphics.Insets;
import android.media.AudioFormat;
import android.media.AudioRecord;
import android.media.MediaMetadataRetriever;
import android.media.MediaRecorder;
import android.net.Uri;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.provider.MediaStore;
import android.text.InputType;
import android.util.Log;
import android.view.View;
import android.view.WindowInsets;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.Toast;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.TimeZone;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;

/**
 * Single JNI entry point (call(Activity, method, payloadJson) -> json) plus
 * three native callbacks implemented in Rust (libpolarb.so).
 */
public final class NativeBridge {
    private static final String TAG = "PolarB";

    public static final int REQ_PICK_AUDIO = 4101;
    public static final int REQ_PERMS = 4103;

    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static final Object EVENT_LOCK = new Object();
    private static final List<String> EVENTS = new ArrayList<>();

    private static volatile Activity activity;
    private static volatile CountDownLatch permLatch;
    private static volatile String[] permRequested;

    static {
        try {
            System.loadLibrary("polarb");
        } catch (Throwable t) {
            Log.e(TAG, "loadLibrary failed", t);
        }
    }

    private NativeBridge() {}

    static native void nativeOnEnded();
    static native void nativeOnError(String message);

    static void notifyPlaybackEnded() {
        try {
            nativeOnEnded();
        } catch (Throwable t) {
            Log.e(TAG, "nativeOnEnded", t);
        }
    }

    static void notifyPlaybackError(String message) {
        try {
            nativeOnError(message == null ? "playback error" : message);
        } catch (Throwable t) {
            Log.e(TAG, "nativeOnError", t);
        }
    }

    static void attachActivity(Activity a) {
        activity = a;
    }

    static void detachActivity(Activity a) {
        if (activity == a) activity = null;
    }

    static void log(String msg) {
        Log.d(TAG, String.valueOf(msg));
    }

    // ------------------------------------------------------------------ JNI

    public static String call(Activity act, String method, String payload) {
        try {
            JSONObject args = (payload == null || payload.trim().isEmpty())
                    ? new JSONObject() : new JSONObject(payload);
            if (act != null) activity = act;
            switch (method) {
                case "prompt":
                    return prompt(act, args, false);
                case "confirm":
                    return prompt(act, args, true);
                case "toast":
                    toast(act, args.optString("text", ""));
                    return "{}";
                case "play":
                    PlaybackBridge.play(act, args);
                    return "{}";
                case "pause":
                    PlaybackBridge.pause();
                    return "{}";
                case "resume":
                    PlaybackBridge.resume();
                    return "{}";
                case "restart":
                    PlaybackBridge.restart();
                    return "{}";
                case "seek":
                    PlaybackBridge.seek(args.optLong("ms", 0));
                    return "{}";
                case "stop":
                    PlaybackBridge.stop();
                    return "{}";
                case "setVolume":
                    PlaybackBridge.setVolume((float) args.optDouble("volume", 1.0));
                    return "{}";
                case "setPlaybackParams":
                    PlaybackBridge.setPlaybackParams(
                            (float) args.optDouble("speed", 1.0),
                            (float) args.optDouble("pitch", 1.0));
                    return "{}";
                case "setCrossfade":
                    PlaybackBridge.setCrossfade((float) args.optDouble("secs", 0.0));
                    return "{}";
                case "setEq":
                    PlaybackBridge.setEq(args);
                    return "{}";
                case "poll":
                    return PlaybackBridge.poll().toString();
                case "pollEvents":
                    return pollEvents();
                case "scanAudio":
                    return scanAudio(act).toString();
                case "queryAudio":
                    return queryAudio(act, args.optString("uri", "")).toString();
                case "pickAudio":
                    startPickAudio(act);
                    return "{}";
                case "startLogin":
                    startLogin(act);
                    return "{}";
                case "openUrl":
                    openUrl(act, args.optString("url", ""));
                    return "{}";
                case "share":
                    shareText(act, args.optString("text", ""));
                    return "{}";
                case "recordSample":
                    return recordSample(act, args.optInt("seconds", 8)).toString();
                case "requestNotifications":
                    MAIN.post(() -> {
                        if (act != null && Build.VERSION.SDK_INT >= 33
                                && act.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                                != PackageManager.PERMISSION_GRANTED) {
                            act.requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS}, REQ_PERMS);
                        }
                    });
                    return "{}";
                case "requestMic":
                    MAIN.post(() -> {
                        if (act != null && act.checkSelfPermission(Manifest.permission.RECORD_AUDIO)
                                != PackageManager.PERMISSION_GRANTED) {
                            act.requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, REQ_PERMS);
                        }
                    });
                    return "{}";
                case "insets":
                    return insets(act).toString();
                case "tzOffset":
                    return String.valueOf(TimeZone.getDefault().getOffset(System.currentTimeMillis()) / 1000);
                case "sdk":
                    return String.valueOf(Build.VERSION.SDK_INT);
                case "version":
                    try {
                        return act.getPackageManager().getPackageInfo(act.getPackageName(), 0).versionName;
                    } catch (Throwable t) {
                        return "1.0.0";
                    }
                default:
                    return err("unknown method: " + method);
            }
        } catch (Throwable t) {
            Log.e(TAG, "call(" + method + ") failed", t);
            return err(String.valueOf(t));
        }
    }

    private static String err(String message) {
        try {
            return new JSONObject().put("error", message).toString();
        } catch (Throwable t) {
            return "{\"error\":\"internal\"}";
        }
    }

    private static String waitError() {
        return err("no activity");
    }

    // -------------------------------------------------------------- dialogs

    private static String prompt(Activity act, JSONObject args, boolean confirmOnly) throws Exception {
        if (act == null) return waitError();
        final CountDownLatch latch = new CountDownLatch(1);
        final AtomicReference<String> out = new AtomicReference<>(null);
        final AtomicBoolean answered = new AtomicBoolean(false);
        String title = args.optString("title", "");
        String message = args.optString("message", "");
        String initial = args.optString("initial", "");
        boolean password = args.optBoolean("password", false);
        boolean multiline = args.optBoolean("multiline", false);
        String positive = args.optString("positive", confirmOnly ? "OK" : "Save");
        String negative = args.optString("negative", "Cancel");

        MAIN.post(() -> {
            try {
                AlertDialog.Builder b = new AlertDialog.Builder(act, android.R.style.Theme_Material_Dialog_Alert);
                if (!title.isEmpty()) b.setTitle(title);
                if (!message.isEmpty()) b.setMessage(message);
                EditText edit = null;
                if (!confirmOnly) {
                    edit = new EditText(act);
                    edit.setText(initial);
                    edit.setTextSize(16f);
                    edit.setSelectAllOnFocus(false);
                    if (password) {
                        edit.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
                    } else if (multiline) {
                        edit.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
                        edit.setSingleLine(false);
                        edit.setMinLines(4);
                        edit.setMaxLines(10);
                        edit.setHorizontallyScrolling(false);
                    } else {
                        edit.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
                        edit.setSingleLine(true);
                    }
                    FrameLayout wrap = new FrameLayout(act);
                    int pad = Math.round(20 * act.getResources().getDisplayMetrics().density);
                    wrap.setPadding(pad, pad / 2, pad, 0);
                    wrap.addView(edit);
                    b.setView(wrap);
                }
                final EditText field = edit;
                b.setPositiveButton(positive, (d, w) -> {
                    answered.set(true);
                    out.set(field == null ? "1" : field.getText().toString());
                    latch.countDown();
                });
                b.setNegativeButton(negative, (d, w) -> {
                    if (answered.compareAndSet(false, true)) {
                        out.set(null);
                        latch.countDown();
                    }
                });
                b.setOnCancelListener(d -> {
                    if (answered.compareAndSet(false, true)) {
                        out.set(null);
                        latch.countDown();
                    }
                });
                AlertDialog dlg = b.create();
                dlg.setOnDismissListener(d -> {
                    if (answered.compareAndSet(false, true)) {
                        out.set(null);
                        latch.countDown();
                    }
                });
                dlg.show();
            } catch (Throwable t) {
                if (answered.compareAndSet(false, true)) {
                    out.set(null);
                    latch.countDown();
                }
            }
        });

        boolean done = latch.await(15, TimeUnit.MINUTES);
        JSONObject r = new JSONObject();
        String v = out.get();
        if (!done || v == null) {
            r.put("cancelled", true);
        } else {
            r.put("value", v);
        }
        return r.toString();
    }

    private static void toast(Activity act, String text) {
        if (act == null || text == null || text.isEmpty()) return;
        MAIN.post(() -> {
            try {
                Toast.makeText(act, text, Toast.LENGTH_SHORT).show();
            } catch (Throwable ignored) {}
        });
    }

    // ----------------------------------------------------------- permissions

    static void onPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        CountDownLatch latch = permLatch;
        if (latch != null) latch.countDown();
    }

    private static boolean ensurePermission(Activity act, String permission) {
        if (act == null) return false;
        if (act.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED) return true;
        permRequested = new String[]{permission};
        final CountDownLatch latch = new CountDownLatch(1);
        permLatch = latch;
        final AtomicBoolean posted = new AtomicBoolean(false);
        MAIN.post(() -> {
            try {
                act.requestPermissions(new String[]{permission}, REQ_PERMS);
            } catch (Throwable t) {
                latch.countDown();
            }
        });
        try {
            latch.await(90, TimeUnit.SECONDS);
        } catch (InterruptedException ignored) {
            Thread.currentThread().interrupt();
        }
        permLatch = null;
        return act.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED;
    }

    private static String audioPermission() {
        return Build.VERSION.SDK_INT >= 33
                ? Manifest.permission.READ_MEDIA_AUDIO
                : Manifest.permission.READ_EXTERNAL_STORAGE;
    }

    // ------------------------------------------------------------ media scan

    private static JSONArray scanAudio(Activity act) {
        JSONArray items = new JSONArray();
        if (act == null) return items;
        try {
            String perm = audioPermission();
            if (!ensurePermission(act, perm)) {
                return items;
            }
            ContentResolver cr = act.getContentResolver();
            boolean includeData = Build.VERSION.SDK_INT < 29;
            String[] projection;
            if (includeData) {
                projection = new String[]{
                        MediaStore.Audio.Media._ID,
                        MediaStore.Audio.Media.TITLE,
                        MediaStore.Audio.Media.ARTIST,
                        MediaStore.Audio.Media.ALBUM,
                        MediaStore.Audio.Media.DURATION,
                        MediaStore.Audio.Media.DATA
                };
            } else {
                projection = new String[]{
                        MediaStore.Audio.Media._ID,
                        MediaStore.Audio.Media.TITLE,
                        MediaStore.Audio.Media.ARTIST,
                        MediaStore.Audio.Media.ALBUM,
                        MediaStore.Audio.Media.DURATION
                };
            }
            Cursor c = cr.query(
                    MediaStore.Audio.Media.EXTERNAL_CONTENT_URI,
                    projection,
                    MediaStore.Audio.Media.IS_MUSIC + "!=0 AND " + MediaStore.Audio.Media.DURATION + ">=5000",
                    null,
                    MediaStore.Audio.Media.TITLE + " COLLATE NOCASE ASC");
            if (c == null) return items;
            int iId = c.getColumnIndex(MediaStore.Audio.Media._ID);
            int iTitle = c.getColumnIndex(MediaStore.Audio.Media.TITLE);
            int iArtist = c.getColumnIndex(MediaStore.Audio.Media.ARTIST);
            int iAlbum = c.getColumnIndex(MediaStore.Audio.Media.ALBUM);
            int iDur = c.getColumnIndex(MediaStore.Audio.Media.DURATION);
            int iData = includeData ? c.getColumnIndex(MediaStore.Audio.Media.DATA) : -1;
            int count = 0;
            while (c.moveToNext() && count < 5000) {
                long id = c.getLong(iId);
                String title = c.getString(iTitle);
                String artist = c.getString(iArtist);
                String album = c.getString(iAlbum);
                long dur = c.getLong(iDur);
                if (title == null || title.trim().isEmpty()) continue;
                if (artist == null || artist.trim().isEmpty() || "<unknown>".equals(artist)) artist = "Unknown artist";
                if (album == null) album = "";
                Uri uri = ContentUris.withAppendedId(MediaStore.Audio.Media.EXTERNAL_CONTENT_URI, id);
                JSONObject o = new JSONObject();
                o.put("id", String.valueOf(id));
                o.put("title", title);
                o.put("artist", artist);
                o.put("album", album);
                o.put("duration", dur / 1000L);
                o.put("uri", uri.toString());
                if (iData > 0) {
                    String path = c.getString(iData);
                    if (path != null) o.put("path", path);
                }
                items.put(o);
                count++;
            }
            c.close();
        } catch (Throwable t) {
            Log.e(TAG, "scanAudio", t);
        }
        return items;
    }

    private static JSONObject queryAudio(Activity act, String uriText) {
        JSONObject o = new JSONObject();
        if (act == null || uriText == null || uriText.isEmpty()) return o;
        try {
            Uri uri = Uri.parse(uriText);
            MediaMetadataRetriever mmr = new MediaMetadataRetriever();
            mmr.setDataSource(act, uri);
            String title = mmr.extractMetadata(MediaMetadataRetriever.METADATA_KEY_TITLE);
            String artist = mmr.extractMetadata(MediaMetadataRetriever.METADATA_KEY_ARTIST);
            if (artist == null) artist = mmr.extractMetadata(MediaMetadataRetriever.METADATA_KEY_ALBUMARTIST);
            String album = mmr.extractMetadata(MediaMetadataRetriever.METADATA_KEY_ALBUM);
            String dur = mmr.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION);
            String display = uri.getLastPathSegment();
            if (display != null) display = display.replaceAll("^primary:", "");
            if (title == null || title.trim().isEmpty()) title = display != null ? display : "Local track";
            if (artist == null || artist.trim().isEmpty()) artist = "Unknown artist";
            o.put("uri", uriText);
            o.put("title", title);
            o.put("artist", artist);
            o.put("album", album == null ? "" : album);
            o.put("duration", dur == null ? 0 : Long.parseLong(dur) / 1000L);
            try { mmr.release(); } catch (Throwable ignored) {}
        } catch (Throwable t) {
            try { o.put("error", String.valueOf(t)); } catch (Throwable ignored) {}
        }
        return o;
    }

    // ------------------------------------------------------------- pick files

    private static void startPickAudio(Activity act) {
        if (act == null) return;
        MAIN.post(() -> {
            try {
                Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
                intent.addCategory(Intent.CATEGORY_OPENABLE);
                intent.setType("audio/*");
                intent.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
                act.startActivityForResult(intent, REQ_PICK_AUDIO);
            } catch (Throwable t) {
                pushEvent("pick_error", t.toString());
            }
        });
    }

    static void onActivityResult(int requestCode, int resultCode, Intent data) {
        if (requestCode != REQ_PICK_AUDIO) return;
        JSONArray uris = new JSONArray();
        try {
            if (resultCode == Activity.RESULT_OK && data != null) {
                List<Uri> list = new ArrayList<>();
                ClipData clip = data.getClipData();
                if (clip != null) {
                    for (int i = 0; i < clip.getItemCount(); i++) {
                        Uri u = clip.getItemAt(i).getUri();
                        if (u != null) list.add(u);
                    }
                } else if (data.getData() != null) {
                    list.add(data.getData());
                }
                Activity act = activity;
                for (Uri u : list) {
                    try {
                        if (act != null) {
                            act.getContentResolver().takePersistableUriPermission(
                                    u, Intent.FLAG_GRANT_READ_URI_PERMISSION);
                        }
                    } catch (Throwable ignored) {}
                    uris.put(u.toString());
                }
            }
            JSONObject ev = new JSONObject();
            ev.put("type", "picked");
            ev.put("uris", uris);
            pushEvent(ev.toString());
        } catch (Throwable t) {
            pushEvent("pick_error", t.toString());
        }
    }

    // ----------------------------------------------------------------- login

    private static void startLogin(Activity act) {
        if (act == null) return;
        MAIN.post(() -> {
            try {
                Intent i = new Intent(act, YtLoginActivity.class);
                act.startActivity(i);
            } catch (Throwable t) {
                pushEvent("login_error", t.toString());
            }
        });
    }

    static void finishLogin(String cookie) {
        try {
            JSONObject ev = new JSONObject();
            ev.put("type", "login_cookie");
            ev.put("cookie", cookie == null ? "" : cookie);
            pushEvent(ev.toString());
        } catch (Throwable t) {
            pushEvent("login_error", t.toString());
        }
    }

    private static void openUrl(Activity act, String url) {
        if (act == null || url == null || url.isEmpty()) return;
        MAIN.post(() -> {
            try {
                Intent i = new Intent(Intent.ACTION_VIEW, Uri.parse(url));
                i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                act.startActivity(i);
            } catch (Throwable t) {
                pushEvent("toast", "No app can open this link");
            }
        });
    }

    private static void shareText(Activity act, String text) {
        if (act == null || text == null) return;
        MAIN.post(() -> {
            try {
                Intent i = new Intent(Intent.ACTION_SEND);
                i.setType("text/plain");
                i.putExtra(Intent.EXTRA_TEXT, text);
                act.startActivity(Intent.createChooser(i, "Share"));
            } catch (Throwable ignored) {}
        });
    }

    // ------------------------------------------------------------ mic record

    private static JSONObject recordSample(Activity act, int seconds) {
        JSONObject out = new JSONObject();
        try {
            if (act == null) return out.put("error", "no activity");
            if (!ensurePermission(act, Manifest.permission.RECORD_AUDIO)) {
                return out.put("error", "microphone permission denied");
            }
            int secs = Math.max(3, Math.min(15, seconds));
            int rate = 16000;
            int minBuf = AudioRecord.getMinBufferSize(rate, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT);
            int bufSize = Math.max(minBuf, rate * 2);
            AudioRecord rec = new AudioRecord(MediaRecorder.AudioSource.MIC, rate,
                    AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, bufSize);
            if (rec.getState() != AudioRecord.STATE_INITIALIZED) {
                try { rec.release(); } catch (Throwable ignored) {}
                return out.put("error", "could not open microphone");
            }
            int totalSamples = rate * secs;
            short[] pcm = new short[totalSamples];
            int offset = 0;
            rec.startRecording();
            while (offset < totalSamples) {
                int want = Math.min(4096, totalSamples - offset);
                int n = rec.read(pcm, offset, want);
                if (n <= 0) break;
                offset += n;
            }
            try { rec.stop(); } catch (Throwable ignored) {}
            try { rec.release(); } catch (Throwable ignored) {}
            File dir = new File(act.getFilesDir(), "rec");
            if (!dir.exists()) dir.mkdirs();
            File file = new File(dir, "sample_" + System.currentTimeMillis() + ".wav");
            byte[] header = wavHeader(offset * 2, rate);
            FileOutputStream fos = new FileOutputStream(file);
            fos.write(header);
            byte[] data = new byte[offset * 2];
            for (int i = 0; i < offset; i++) {
                short s = pcm[i];
                data[i * 2] = (byte) (s & 0xff);
                data[i * 2 + 1] = (byte) ((s >> 8) & 0xff);
            }
            fos.write(data);
            fos.close();
            out.put("path", file.getAbsolutePath());
            out.put("seconds", offset / (double) rate);
        } catch (Throwable t) {
            try { out.put("error", String.valueOf(t)); } catch (Throwable ignored) {}
        }
        return out;
    }

    private static void putAscii(ByteArrayOutputStream b, String s) {
        for (int i = 0; i < s.length(); i++) b.write((byte) s.charAt(i));
    }

    private static void putLe32(ByteArrayOutputStream b, int v) {
        b.write(v & 0xff);
        b.write((v >> 8) & 0xff);
        b.write((v >> 16) & 0xff);
        b.write((v >> 24) & 0xff);
    }

    private static byte[] wavHeader(int dataLen, int sampleRate) {
        int byteRate = sampleRate * 2;
        int chunkSize = 36 + dataLen;
        ByteArrayOutputStream b = new ByteArrayOutputStream(44);
        putAscii(b, "RIFF");
        putLe32(b, chunkSize);
        putAscii(b, "WAVE");
        putAscii(b, "fmt ");
        putLe32(b, 16);
        b.write(1); b.write(0);
        b.write(1); b.write(0);
        putLe32(b, sampleRate);
        putLe32(b, byteRate);
        b.write(2); b.write(0);
        b.write(16); b.write(0);
        putAscii(b, "data");
        putLe32(b, dataLen);
        return b.toByteArray();
    }

    // ---------------------------------------------------------------- events

    private static void pushEvent(String type, String message) {
        try {
            JSONObject ev = new JSONObject();
            ev.put("type", type);
            ev.put("message", message == null ? "" : message);
            pushEvent(ev.toString());
        } catch (Throwable ignored) {}
    }

    static void pushEvent(String json) {
        synchronized (EVENT_LOCK) {
            if (EVENTS.size() > 200) EVENTS.remove(0);
            EVENTS.add(json);
        }
    }

    private static String pollEvents() {
        try {
            JSONArray arr = new JSONArray();
            synchronized (EVENT_LOCK) {
                for (String s : EVENTS) arr.put(new JSONObject(s));
                EVENTS.clear();
            }
            JSONObject r = new JSONObject();
            r.put("events", arr);
            return r.toString();
        } catch (Throwable t) {
            return "{\"events\":[]}";
        }
    }

    // ---------------------------------------------------------------- insets

    private static JSONArray insets(Activity act) {
        JSONArray arr = new JSONArray();
        for (int i = 0; i < 4; i++) arr.put(0);
        if (act == null) return arr;
        final CountDownLatch latch = new CountDownLatch(1);
        final float[] out = new float[]{0, 0, 0, 0};
        MAIN.post(() -> {
            try {
                View v = act.getWindow().getDecorView();
                WindowInsets wi = v.getRootWindowInsets();
                float d = act.getResources().getDisplayMetrics().density;
                if (wi != null) {
                    if (Build.VERSION.SDK_INT >= 30) {
                        Insets in = wi.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
                        out[0] = in.left / d;
                        out[1] = in.top / d;
                        out[2] = in.right / d;
                        out[3] = in.bottom / d;
                    } else {
                        out[0] = wi.getSystemWindowInsetLeft() / d;
                        out[1] = wi.getSystemWindowInsetTop() / d;
                        out[2] = wi.getSystemWindowInsetRight() / d;
                        out[3] = wi.getSystemWindowInsetBottom() / d;
                    }
                }
            } catch (Throwable t) {
                Log.w(TAG, "insets", t);
            } finally {
                latch.countDown();
            }
        });
        try {
            latch.await(1, TimeUnit.SECONDS);
        } catch (InterruptedException ignored) {}
        JSONArray res = new JSONArray();
        try {
            for (float f : out) res.put((double) f);
        } catch (Throwable ignored) {}
        return res;
    }
}
