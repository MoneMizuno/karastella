package io.github.karastella;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.drawable.BitmapDrawable;
import android.graphics.drawable.Drawable;
import android.media.AudioAttributes;
import android.media.AudioDeviceCallback;
import android.media.AudioDeviceInfo;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.media.AudioPlaybackConfiguration;
import android.media.MediaMetadata;
import android.media.session.MediaSession;
import android.media.session.PlaybackState;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.util.Log;
import java.util.List;
import java.util.concurrent.ConcurrentLinkedQueue;
import org.json.JSONObject;

/**
 * 通知區與鎖定畫面的播放控制（design/player §5.2）：媒體工作階段（MediaSession）＋媒體樣式的通知＋
 * 「媒體播放」的前景服務（退到背景、關螢幕照樣播）。和浮動歌詞的通知分開兩則。
 *
 * Rust 的播放器每 0.2 秒把狀態交過來（{@link #update}，JSON），通知區、鎖定畫面、耳機與藍牙按鍵的指令與音訊焦點、裝置變化的
 * 事件排進 {@link #EVENTS}，Rust 一筆一筆取（{@link #take}）；要不要暫停、恢復由 Rust 照設定決定（media_focus.rs，§5.8）。
 * 跑在 App 自己的行程（和播放器同一個）。
 */
public class PlaybackService extends Service {
    static final String TAG = "Karastella";
    static final String ACTION_CMD = "io.github.karastella.playback.CMD";
    static final String EXTRA_CMD = "cmd";
    /** 暫停超過這麼久就收起前景服務（通知變成可以滑掉；§5.2）。 */
    static final long IDLE_MS = 10 * 60 * 1000;

    /** 指令（play、pause、toggle、next、prev、seek:毫秒）與事件（focus-loss…，見 media_focus.rs 的 Event::parse）。 */
    static final ConcurrentLinkedQueue<String> EVENTS = new ConcurrentLinkedQueue<>();

    private static final Object LOCK = new Object();
    private static MediaSession session;
    private static PlaybackService running;
    /** 最新的狀態（服務還沒起來時先記著）。 */
    private static JSONObject last;
    private static Context app;
    /** 這首的封面（縮過的；沒有封面時是 App 圖示）。 */
    private static Bitmap art;
    /** 封面的最大邊（通知與鎖定畫面用的縮圖）。 */
    static final int ART_PX = 512;
    /** 第幾次交封面：解碼完時已經換歌就丟掉。 */
    private static int artSeq;

    private static AudioManager am;
    private static AudioFocusRequest focus;
    private static boolean hasFocus;
    /** 長時間被拿走焦點：之後看「別的 App 停了沒」。 */
    private static boolean lostLong;
    private static boolean duckPauses;
    private static boolean devicesReady;

    private final Handler handler = new Handler(Looper.getMainLooper());
    private boolean foreground;
    private final Runnable idle = new Runnable() {
        @Override
        public void run() {
            if (foreground) {
                stopForeground(STOP_FOREGROUND_DETACH);
                foreground = false;
                Log.i(TAG, "播放控制：暫停太久，收起前景服務");
            }
        }
    };

    static String take() {
        return EVENTS.poll();
    }

    /** Rust 交來的狀態（JSON：title、artist、album、duration、position、playing、speed、duck_pauses、labels）。 */
    static void update(Context c, String json) {
        final JSONObject j;
        try {
            j = new JSONObject(json);
        } catch (org.json.JSONException e) {
            Log.w(TAG, "播放控制：狀態讀不了 " + e);
            return;
        }
        synchronized (LOCK) {
            app = c.getApplicationContext();
            last = j;
            try {
                ensureSession(app);
            } catch (RuntimeException e) {
                // 建到一半失敗（例：在沒有 Looper 的執行緒建）：放掉、清回空的，下次再試，不留半套
                Log.w(TAG, "播放控制：媒體工作階段建不起來 " + e);
                if (session != null) {
                    session.release();
                }
                session = null;
                am = null;
                return;
            }
            applySession(j);
            boolean playing = j.optBoolean("playing");
            duckPauses = j.optBoolean("duck_pauses");
            if (playing) {
                requestFocus(app);
            }
            if (running == null) {
                if (playing) {
                    try {
                        app.startForegroundService(new Intent(app, PlaybackService.class));
                    } catch (RuntimeException e) {
                        // Android 12 起在背景不能開前景服務（例：插播結束時才恢復）：照樣播，只是沒有通知
                        Log.w(TAG, "播放控制：前景服務開不起來 " + e);
                    }
                }
            } else {
                running.refresh(j);
            }
        }
    }

    /** Rust 交來的封面（原始圖檔；空的＝沒有）：在背景解碼、縮到 {@link #ART_PX} 以內，解不了就用 App 圖示。 */
    static void art(Context c, byte[] data) {
        final Context ac = c.getApplicationContext();
        final int seq;
        synchronized (LOCK) {
            seq = ++artSeq;
        }
        new Thread(() -> {
            Bitmap b = decode(data);
            if (b == null) {
                b = appIcon(ac);
            }
            synchronized (LOCK) {
                if (seq != artSeq) {
                    return;
                }
                art = b;
                final JSONObject j = last;
                if (j == null || session == null) {
                    return;
                }
                applySession(j);
                final PlaybackService s = running;
                if (s != null) {
                    s.handler.post(() -> {
                        synchronized (LOCK) {
                            if (running == s && last != null) {
                                s.refresh(last);
                            }
                        }
                    });
                }
            }
        }, "karastella-art").start();
    }

    /** 解碼並縮小（先僅讀取尺寸、照 2 的次方縮）；空的或壞的回 null。 */
    static Bitmap decode(byte[] data) {
        if (data == null || data.length == 0) {
            return null;
        }
        try {
            BitmapFactory.Options o = new BitmapFactory.Options();
            o.inJustDecodeBounds = true;
            BitmapFactory.decodeByteArray(data, 0, data.length, o);
            if (o.outWidth <= 0 || o.outHeight <= 0) {
                return null;
            }
            int sample = 1;
            while (Math.max(o.outWidth, o.outHeight) / (sample * 2) >= ART_PX) {
                sample *= 2;
            }
            BitmapFactory.Options d = new BitmapFactory.Options();
            d.inSampleSize = sample;
            Bitmap b = BitmapFactory.decodeByteArray(data, 0, data.length, d);
            if (b == null) {
                return null;
            }
            int w = b.getWidth();
            int h = b.getHeight();
            int m = Math.max(w, h);
            if (m > ART_PX) {
                b = Bitmap.createScaledBitmap(b, Math.max(1, w * ART_PX / m), Math.max(1, h * ART_PX / m), true);
            }
            return b;
        } catch (RuntimeException | OutOfMemoryError e) {
            Log.w(TAG, "播放控制：封面解不了 " + e);
            return null;
        }
    }

    /** App 圖示畫成點陣（沒有封面時用；§5.2）。 */
    static Bitmap appIcon(Context c) {
        try {
            Drawable d = c.getPackageManager().getApplicationIcon(c.getApplicationInfo());
            if (d instanceof BitmapDrawable) {
                Bitmap b = ((BitmapDrawable) d).getBitmap();
                if (b != null) {
                    return b;
                }
            }
            int px = 256;
            Bitmap b = Bitmap.createBitmap(px, px, Bitmap.Config.ARGB_8888);
            Canvas cv = new Canvas(b);
            d.setBounds(0, 0, px, px);
            d.draw(cv);
            return b;
        } catch (RuntimeException e) {
            return null;
        }
    }

    private static void ensureSession(Context c) {
        if (session != null) {
            return;
        }
        session = new MediaSession(c, "Karastella");
        session.setCallback(new MediaSession.Callback() {
            @Override
            public void onPlay() {
                EVENTS.add("play");
            }

            @Override
            public void onPause() {
                EVENTS.add("pause");
            }

            @Override
            public void onStop() {
                EVENTS.add("pause");
            }

            @Override
            public void onSkipToNext() {
                EVENTS.add("next");
            }

            @Override
            public void onSkipToPrevious() {
                EVENTS.add("prev");
            }

            @Override
            public void onSeekTo(long pos) {
                EVENTS.add("seek:" + pos);
            }
        });
        session.setActive(true);
        am = c.getSystemService(AudioManager.class);
        // 裝置變化：拔耳機、藍牙斷線、接回（登記時系統先把現有的裝置報一次「加入」，那一次不算）
        am.registerAudioDeviceCallback(new AudioDeviceCallback() {
            @Override
            public void onAudioDevicesAdded(AudioDeviceInfo[] ds) {
                if (!devicesReady) {
                    devicesReady = true;
                    return;
                }
                for (AudioDeviceInfo d : ds) {
                    if (d.isSink() && (wired(d) || bt(d))) {
                        EVENTS.add("replug");
                        return;
                    }
                }
            }

            @Override
            public void onAudioDevicesRemoved(AudioDeviceInfo[] ds) {
                for (AudioDeviceInfo d : ds) {
                    if (d.isSink() && wired(d)) {
                        EVENTS.add("unplug-wired");
                        return;
                    }
                    if (d.isSink() && bt(d)) {
                        EVENTS.add("unplug-bt");
                        return;
                    }
                }
            }
        }, new Handler(Looper.getMainLooper()));
        // 長時間被拿走焦點之後：別的 App 都不播了＝「對方停了」
        am.registerAudioPlaybackCallback(new AudioManager.AudioPlaybackCallback() {
            @Override
            public void onPlaybackConfigChanged(List<AudioPlaybackConfiguration> cs) {
                if (!lostLong) {
                    return;
                }
                for (AudioPlaybackConfiguration p : cs) {
                    int u = p.getAudioAttributes().getUsage();
                    if (u == AudioAttributes.USAGE_MEDIA || u == AudioAttributes.USAGE_GAME) {
                        return;
                    }
                }
                lostLong = false;
                EVENTS.add("others-stopped");
            }
        }, new Handler(Looper.getMainLooper()));
    }

    private static boolean wired(AudioDeviceInfo d) {
        int t = d.getType();
        return t == AudioDeviceInfo.TYPE_WIRED_HEADSET || t == AudioDeviceInfo.TYPE_WIRED_HEADPHONES
                || t == AudioDeviceInfo.TYPE_USB_HEADSET || t == AudioDeviceInfo.TYPE_LINE_ANALOG;
    }

    private static boolean bt(AudioDeviceInfo d) {
        int t = d.getType();
        return t == AudioDeviceInfo.TYPE_BLUETOOTH_A2DP || t == AudioDeviceInfo.TYPE_BLUETOOTH_SCO
                || (Build.VERSION.SDK_INT >= 31
                        && (t == AudioDeviceInfo.TYPE_BLE_HEADSET || t == AudioDeviceInfo.TYPE_BLE_SPEAKER));
    }

    private static void applySession(JSONObject j) {
        MediaMetadata.Builder m = new MediaMetadata.Builder()
                .putString(MediaMetadata.METADATA_KEY_TITLE, j.optString("title"))
                .putString(MediaMetadata.METADATA_KEY_ARTIST, j.optString("artist"))
                .putString(MediaMetadata.METADATA_KEY_ALBUM, j.optString("album"))
                .putLong(MediaMetadata.METADATA_KEY_DURATION, j.optLong("duration"));
        if (art != null) {
            m.putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, art);
        }
        session.setMetadata(m.build());
        boolean playing = j.optBoolean("playing");
        long actions = PlaybackState.ACTION_PLAY | PlaybackState.ACTION_PAUSE | PlaybackState.ACTION_PLAY_PAUSE
                | PlaybackState.ACTION_SKIP_TO_NEXT | PlaybackState.ACTION_SKIP_TO_PREVIOUS
                | PlaybackState.ACTION_SEEK_TO | PlaybackState.ACTION_STOP;
        session.setPlaybackState(new PlaybackState.Builder()
                .setActions(actions)
                .setState(playing ? PlaybackState.STATE_PLAYING : PlaybackState.STATE_PAUSED,
                        j.optLong("position"), playing ? (float) j.optDouble("speed", 1.0) : 0f)
                .build());
    }

    private static void requestFocus(Context c) {
        if (hasFocus || am == null) {
            return;
        }
        AudioAttributes attrs = new AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_MEDIA)
                .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                .build();
        // 「可以壓低音量的插播」預設讓系統自己壓低；設定成別的處置時才要收到那個訊號（setWillPauseWhenDucked）
        focus = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                .setAudioAttributes(attrs)
                .setWillPauseWhenDucked(duckPauses)
                .setOnAudioFocusChangeListener(new AudioManager.OnAudioFocusChangeListener() {
                    @Override
                    public void onAudioFocusChange(int change) {
                        onFocus(change);
                    }
                }, new Handler(Looper.getMainLooper()))
                .build();
        hasFocus = am.requestAudioFocus(focus) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED;
        lostLong = false;
    }

    private static void onFocus(int change) {
        switch (change) {
            case AudioManager.AUDIOFOCUS_GAIN:
                hasFocus = true;
                EVENTS.add("focus-gain");
                break;
            case AudioManager.AUDIOFOCUS_LOSS:
                hasFocus = false;
                lostLong = true;
                EVENTS.add("focus-loss");
                break;
            case AudioManager.AUDIOFOCUS_LOSS_TRANSIENT:
                EVENTS.add(inCall() ? "call" : alarmRinging() ? "alarm" : "focus-transient");
                break;
            case AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK:
                EVENTS.add("focus-duck");
                break;
            default:
                break;
        }
    }

    /** 正在通話或響鈴（不必讀電話狀態的權限：看音訊模式）。 */
    private static boolean inCall() {
        int m = am.getMode();
        return m == AudioManager.MODE_IN_CALL || m == AudioManager.MODE_IN_COMMUNICATION
                || m == AudioManager.MODE_RINGTONE || (Build.VERSION.SDK_INT >= 33 && m == AudioManager.MODE_CALL_REDIRECT);
    }

    private static boolean alarmRinging() {
        for (AudioPlaybackConfiguration p : am.getActivePlaybackConfigurations()) {
            if (p.getAudioAttributes().getUsage() == AudioAttributes.USAGE_ALARM) {
                return true;
            }
        }
        return false;
    }

    @Override
    public IBinder onBind(Intent i) {
        return null;
    }

    @Override
    public void onCreate() {
        super.onCreate();
        synchronized (LOCK) {
            running = this;
            JSONObject j = last == null ? new JSONObject() : last;
            goForeground(j);
        }
    }

    @Override
    public int onStartCommand(Intent i, int flags, int id) {
        if (i != null && ACTION_CMD.equals(i.getAction())) {
            String cmd = i.getStringExtra(EXTRA_CMD);
            if (cmd != null) {
                EVENTS.add(cmd);
            }
        }
        return START_NOT_STICKY;
    }

    private void goForeground(JSONObject j) {
        Notification n = notification(j);
        if (Build.VERSION.SDK_INT >= 29) {
            startForeground(2, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);
        } else {
            startForeground(2, n);
        }
        foreground = true;
        handler.removeCallbacks(idle);
        if (!j.optBoolean("playing")) {
            handler.postDelayed(idle, IDLE_MS);
        }
    }

    private void refresh(JSONObject j) {
        boolean playing = j.optBoolean("playing");
        if (playing && !foreground) {
            try {
                goForeground(j);
                return;
            } catch (RuntimeException e) {
                Log.w(TAG, "播放控制：回到前景服務失敗 " + e);
            }
        }
        getSystemService(NotificationManager.class).notify(2, notification(j));
        handler.removeCallbacks(idle);
        if (!playing) {
            handler.postDelayed(idle, IDLE_MS);
        }
    }

    private PendingIntent cmd(String c, int code) {
        return PendingIntent.getService(this, code,
                new Intent(this, PlaybackService.class).setAction(ACTION_CMD).putExtra(EXTRA_CMD, c),
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    private Notification notification(JSONObject j) {
        NotificationManager nm = getSystemService(NotificationManager.class);
        JSONObject l = j.optJSONObject("labels");
        String channel = l == null ? "播放控制" : l.optString("channel", "播放控制");
        nm.createNotificationChannel(new NotificationChannel("playback", channel, NotificationManager.IMPORTANCE_LOW));
        boolean playing = j.optBoolean("playing");
        PendingIntent open = PendingIntent.getActivity(this, 10,
                new Intent(this, KarastellaActivity.class), PendingIntent.FLAG_IMMUTABLE);
        String prev = l == null ? "上一首" : l.optString("prev", "上一首");
        String next = l == null ? "下一首" : l.optString("next", "下一首");
        String play = l == null ? "播放" : l.optString("play", "播放");
        String pause = l == null ? "暫停" : l.optString("pause", "暫停");
        Notification.MediaStyle style = new Notification.MediaStyle().setShowActionsInCompactView(0, 1, 2);
        if (session != null) {
            // 媒體工作階段建不起來時（update 的說明）照樣出通知，只是沒有接到工作階段
            style.setMediaSession(session.getSessionToken());
        }
        Notification.Builder b = new Notification.Builder(this, "playback")
                .setSmallIcon(android.R.drawable.ic_media_play)
                .setContentTitle(j.optString("title"))
                .setContentText(j.optString("artist"))
                .setSubText(j.optString("album"))
                .setContentIntent(open)
                .setVisibility(Notification.VISIBILITY_PUBLIC)
                .setOngoing(playing)
                .setLargeIcon(art)
                .addAction(new Notification.Action.Builder(
                        android.graphics.drawable.Icon.createWithResource(this, android.R.drawable.ic_media_previous),
                        prev, cmd("prev", 11)).build())
                .addAction(new Notification.Action.Builder(
                        android.graphics.drawable.Icon.createWithResource(this,
                                playing ? android.R.drawable.ic_media_pause : android.R.drawable.ic_media_play),
                        playing ? pause : play, cmd(playing ? "pause" : "play", 12)).build())
                .addAction(new Notification.Action.Builder(
                        android.graphics.drawable.Icon.createWithResource(this, android.R.drawable.ic_media_next),
                        next, cmd("next", 13)).build())
                .setStyle(style);
        return b.build();
    }

    /** App 結束（選單的「結束」）：放掉焦點、收起通知與工作階段。 */
    static void shutdown(Context c) {
        synchronized (LOCK) {
            if (am != null && focus != null) {
                am.abandonAudioFocusRequest(focus);
            }
            hasFocus = false;
            if (session != null) {
                session.setActive(false);
                session.release();
                session = null;
            }
            if (running != null) {
                running.stopForeground(STOP_FOREGROUND_REMOVE);
                running.stopSelf();
            }
        }
    }

    @Override
    public void onDestroy() {
        handler.removeCallbacks(idle);
        synchronized (LOCK) {
            if (running == this) {
                running = null;
            }
        }
        super.onDestroy();
    }
}
