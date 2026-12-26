package io.github.karastella;

import android.content.ComponentName;
import android.media.MediaMetadata;
import android.media.session.MediaController;
import android.media.session.MediaSessionManager;
import android.media.session.PlaybackState;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.service.notification.NotificationListenerService;
import android.util.Log;
import java.util.ArrayList;
import java.util.List;

/**
 * 跟著別的音樂 App 的歌。系統的媒體工作階段要「通知存取」權限（使用者在系統設定開；
 * App 的設定頁「跟著別的音樂 App 的歌」帶他過去）。跑在 :overlay 行程（和浮動歌詞同一個行程）：讀到的曲目與播放狀態交給 Rust，
 * Rust 當成另一個播放器（android-media）經 player-bridge 報給同一個 Hub，對時、換曲、停止和主 App 的歌同一套規則。
 *
 * 跟哪一個工作階段：正在播的那一個；都沒在播時跟最後一個在播的。位置交給 Rust 的時候照「位置＋經過時間×速度」推到這一刻。
 */
public class MediaListener extends NotificationListenerService {
    static final String TAG = "Karastella";

    static {
        System.loadLibrary("karastella_ui_slint");
    }

    /** 這一刻的樣子（沒有在放＝title 是 null）。position：推到這一刻的位置（毫秒）。 */
    static native void nativeMedia(String pkg, String title, String artist, String album, long durationMs,
            boolean playing, long positionMs, float speed);

    private MediaSessionManager msm;
    private final List<MediaController> watched = new ArrayList<>();
    private final Handler h = new Handler(Looper.getMainLooper());
    private MediaController current;

    private final MediaSessionManager.OnActiveSessionsChangedListener changed = this::watch;

    @Override
    public void onListenerConnected() {
        super.onListenerConnected();
        msm = getSystemService(MediaSessionManager.class);
        ComponentName me = new ComponentName(this, MediaListener.class);
        try {
            msm.addOnActiveSessionsChangedListener(changed, me);
            watch(msm.getActiveSessions(me));
        } catch (SecurityException e) {
            Log.i(TAG, "媒體工作階段讀不了：" + e);
        }
        Log.i(TAG, "通知存取已連上（跟著別的音樂 App 的歌）");
    }

    @Override
    public void onListenerDisconnected() {
        if (msm != null) {
            msm.removeOnActiveSessionsChangedListener(changed);
        }
        for (MediaController c : watched) {
            c.unregisterCallback(cb);
        }
        watched.clear();
        current = null;
        report();
        super.onListenerDisconnected();
    }

    private void watch(List<MediaController> list) {
        for (MediaController c : watched) {
            c.unregisterCallback(cb);
        }
        watched.clear();
        if (list != null) {
            for (MediaController c : list) {
                // 自己這個 App 不跟（主 App 自己播的歌另外經 player-bridge 報）
                if (getPackageName().equals(c.getPackageName())) {
                    continue;
                }
                watched.add(c);
                c.registerCallback(cb, h);
            }
        }
        pick();
    }

    /** 跟哪一個：正在播的優先；都沒在播時留著原本那一個（還在清單裡的話）。 */
    private void pick() {
        MediaController playing = null;
        for (MediaController c : watched) {
            PlaybackState s = c.getPlaybackState();
            if (s != null && s.getState() == PlaybackState.STATE_PLAYING) {
                playing = c;
                break;
            }
        }
        if (playing != null) {
            current = playing;
        } else if (current != null && !watched.contains(current)) {
            current = watched.isEmpty() ? null : watched.get(0);
        } else if (current == null && !watched.isEmpty()) {
            current = watched.get(0);
        }
        report();
    }

    private final MediaController.Callback cb = new MediaController.Callback() {
        @Override
        public void onMetadataChanged(MediaMetadata m) {
            pick();
        }

        @Override
        public void onPlaybackStateChanged(PlaybackState s) {
            pick();
        }

        @Override
        public void onSessionDestroyed() {
            pick();
        }
    };

    private void report() {
        MediaController c = current;
        if (c == null) {
            nativeMedia("", null, null, null, 0, false, 0, 0f);
            return;
        }
        MediaMetadata m = c.getMetadata();
        PlaybackState s = c.getPlaybackState();
        String title = m == null ? null : m.getString(MediaMetadata.METADATA_KEY_TITLE);
        String artist = m == null ? null : m.getString(MediaMetadata.METADATA_KEY_ARTIST);
        String album = m == null ? null : m.getString(MediaMetadata.METADATA_KEY_ALBUM);
        long dur = m == null ? 0 : m.getLong(MediaMetadata.METADATA_KEY_DURATION);
        boolean playing = s != null && s.getState() == PlaybackState.STATE_PLAYING;
        long pos = 0;
        float speed = 1f;
        if (s != null) {
            speed = s.getPlaybackSpeed();
            pos = s.getPosition();
            if (playing && s.getLastPositionUpdateTime() > 0) {
                pos += (long) ((SystemClock.elapsedRealtime() - s.getLastPositionUpdateTime()) * speed);
            }
        }
        nativeMedia(c.getPackageName(), title, artist, album, Math.max(0, dur), playing, Math.max(0, pos), speed);
    }
}
