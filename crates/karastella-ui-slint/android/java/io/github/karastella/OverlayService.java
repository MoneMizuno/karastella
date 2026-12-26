package io.github.karastella;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.ServiceInfo;
import android.graphics.PixelFormat;
import android.graphics.SurfaceTexture;
import android.os.Build;
import android.os.IBinder;
import android.provider.Settings;
import android.util.DisplayMetrics;
import android.util.Log;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.Surface;
import android.view.TextureView;
import android.view.View;
import android.view.WindowManager;
import java.util.Locale;

/**
 * 浮動歌詞：浮在別的 App 上面的一條透明歌詞（TYPE_APPLICATION_OVERLAY）。
 * 跑在自己的行程（manifest 的 android:process=":overlay"）；畫面由 Rust（libkarastella_ui_slint.so 的 android_overlay）
 * 用軟體繪製器直接畫進 TextureView 的 Surface，這裡只管視窗、穿透與互動模式、拖移、前景服務的通知列。
 *
 * 穿透（平常）：FLAG_NOT_TOUCHABLE，而且視窗整體不透明度不超過系統上限（Android 12 起「不受信任觸控遮擋」的規則，
 * 預設 0.8）——超過的話點擊會被系統丟掉，連下面的 App 都收不到（§7.1）。要用 TextureView：SurfaceView 自己算一層遮擋，
 * 疊起來超過上限。互動模式：拿掉 FLAG_NOT_TOUCHABLE、不透明度 1.0，可以拖移；通知列的「互動模式」鈕切換。
 */
public class OverlayService extends Service {
    static final String TAG = "Karastella";
    static final String ACTION_TOGGLE = "io.github.karastella.overlay.TOGGLE";
    static final String ACTION_STOP = "io.github.karastella.overlay.STOP";
    static final String ACTION_KEEP = "io.github.karastella.overlay.KEEP";
    /** 通知展開後的 −50 ms、＋50 ms */
    static final String ACTION_NUDGE_MINUS = "io.github.karastella.overlay.NUDGE_MINUS";
    static final String ACTION_NUDGE_PLUS = "io.github.karastella.overlay.NUDGE_PLUS";
    /** App 看得到自己的歌詞（播放畫面、打點）時藏起來，離開就出現（`[overlay] android_in_app`）。
     *  App 那邊送廣播（服務沒開時沒人收，不會順手把它打開）；打開服務時也帶在 Intent 的 extra 裡。 */
    static final String ACTION_APP_SCREEN = "io.github.karastella.overlay.APP_SCREEN";
    static final String EXTRA_HIDDEN = "hidden";

    /** 正在顯示的那一個（快速設定那一格問；同一個行程）。 */
    static volatile OverlayService running;

    static {
        System.loadLibrary("karastella_ui_slint");
    }

    static native void nativeInit(String dir, String lang);

    /** 系統的三個顏色（"#視窗底色,#文字,#強調色"；樣式包的 system:window／system:text／system:highlight）。 */
    static native void nativeSystemColors(String colors);

    static native void nativeAttach(Object surface, int width, int height, float scale);

    static native void nativeDetach();

    static native void nativeInteractive(boolean on);

    static native String nativeTr(String src);

    static native void nativeDisable();

    static native int nativeWantedHeight();

    static native boolean nativePassThrough();
    /** 設定的不透明度（百分比，30～100）。 */
    static native int nativeOpacity();
    /** 互動模式閒置幾秒回到穿透（0＝不自動結束）。 */
    static native int nativeIdleSeconds();
    /** 記著的位置與寬度變了幾次（變了就照新的重擺）。 */
    static native int nativeBoxGeneration();
    /** 報系統的高對比開著嗎。 */
    static native void nativeContrast(boolean on);

    static native int nativeSavedY();

    static native void nativeSaveY(int permille);

    /** 拖把手改過的左邊與寬度（螢幕寬度的千分比；-1＝沒有記＝整個螢幕寬；design/player §5.4 D）。 */
    static native int nativeSavedX();

    static native int nativeSavedW();

    static native void nativeSaveBox(int xPermille, int wPermille);

    /** 整體字級（%）：兩指捏合從這裡起算；捏合中先照新的字級畫，放開才存（§5.7 D-1）。 */
    static native int nativeFontScale();

    static native void nativeScalePreview(int percent);

    static native void nativeSaveScale(int percent);

    /** 目前這首（JSON；沒有時空字串）：通知列「改選歌詞」帶給 App 的設定頁。 */
    static native String nativeNowSong();

    /** 換曲的序號（變了就重做通知，讓「改選歌詞」帶的是這首）。 */
    static native int nativeSongSerial();

    /** 螢幕常亮（design/player §5.1、§5.7 A）：視窗要不要帶「保持螢幕亮著」；電量讀不到時 pct 給 -1。 */
    static native boolean nativeKeepAwake(int pct, boolean charging);

    /** 常亮這一次的開關（通知的動作與快速設定那一格顯示用）。 */
    static native boolean nativeKeepSwitch();

    /** 通知的動作、快速設定那一格：這一次的開關反過來，回傳反過來之後的值。 */
    static native boolean nativeKeepToggle();
    /** 手指按在互動模式右上角的時間微調那一組上嗎（視窗的像素） */
    static native boolean nativeNudgeHit(float x, float y);
    /** 交給 Slint 的觸控（0 按下、1 移動、2 放開、3 取消；只有按在那一組上的那一次） */
    static native void nativeNudgePointer(int kind, float x, float y);
    /** 時間微調的動作（0 −50、1 ＋50；通知列用） */
    static native void nativeNudge(int action);
    /** 目前的本首微調（毫秒；通知的內文用） */
    static native long nativeNudgeMs();
    /** 「微調 +120 ms」（照介面語言；通知用） */
    static native String nativeNudgeText();

    private WindowManager wm;
    private TextureView view;
    private Surface surface;
    private WindowManager.LayoutParams lp;
    private boolean interactive;
    /** 互動模式最後一次碰到歌詞（或按通知的按鈕）的時刻。 */
    private long touchedAt;
    private int boxGeneration;
    private float passAlpha = 0.8f;
    /** 設定的不透明度（`[overlay] android_opacity`，0.3～1.0；穿透時再受系統上限限制）。 */
    private float userAlpha = 1.0f;
    /** App 正顯示自己的歌詞：整個視窗透明、不收觸控（不拆視窗，來回很快）。 */
    private boolean hiddenByApp;
    private boolean receiving;
    private final BroadcastReceiver appScreen = new BroadcastReceiver() {
        @Override
        public void onReceive(Context c, Intent i) {
            setHiddenByApp(i.getBooleanExtra(EXTRA_HIDDEN, false));
        }
    };
    private boolean added;
    /** 穿透（PV-304；設定可關＝完全不透明、不讓點穿過去）。 */
    private boolean pass = true;
    private int screenH;
    private int screenW;
    private int songSerial = -1;
    /** 常亮：目前有沒有帶旗標、通知上顯示的開關、電量（每 10 秒讀一次）。 */
    private boolean keeping;
    private boolean keepSwitch;
    private int batteryPct = -1;
    private boolean charging;
    private int batteryAge = 1000;
    private final android.os.Handler handler = new android.os.Handler(android.os.Looper.getMainLooper());
    /** 每半秒：照內容調高度、照設定換穿透。 */
    private final Runnable poll = new Runnable() {
        @Override
        public void run() {
            if (!added) {
                return;
            }
            boolean changed = false;
            int want = nativeWantedHeight();
            if (want > 0 && Math.abs(want - lp.height) > 4) {
                lp.height = want;
                changed = true;
            }
            boolean p = nativePassThrough();
            float ua = nativeOpacity() / 100f;
            if (p != pass || ua != userAlpha) {
                pass = p;
                userAlpha = ua;
                applyFlags();
                changed = true;
            }
            int gen = nativeBoxGeneration();
            if (gen != boxGeneration) {
                boxGeneration = gen;
                placeWindow();
                changed = true;
                Log.i(TAG, "浮動歌詞：照記著的位置與寬度重擺");
            }
            int idle = nativeIdleSeconds();
            if (interactive && idle > 0
                    && android.os.SystemClock.elapsedRealtime() - touchedAt >= idle * 1000L) {
                Log.i(TAG, "浮動歌詞：閒置 " + idle + " 秒，結束互動模式");
                setInteractive(false);
            }
            if (++batteryAge >= 20) {
                batteryAge = 0;
                readBattery();
                nativeContrast(KarastellaActivity.highContrast(OverlayService.this));
            }
            // 螢幕常亮：鎖定畫面時系統不畫這個視窗，旗標跟著失效（§5.1）
            boolean k = nativeKeepAwake(batteryPct, charging);
            if (k != keeping) {
                keeping = k;
                if (k) {
                    lp.flags |= WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON;
                } else {
                    lp.flags &= ~WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON;
                }
                changed = true;
                Log.i(TAG, "浮動歌詞：螢幕常亮 " + k);
            }
            if (changed) {
                wm.updateViewLayout(view, lp);
            }
            int serial = nativeSongSerial();
            boolean sw = nativeKeepSwitch();
            long ms = nativeNudgeMs();
            if (serial != songSerial || sw != keepSwitch || ms != nudgeMs) {
                songSerial = serial;
                nudgeMs = ms;
                if (sw != keepSwitch) {
                    keepSwitch = sw;
                    KeepAwakeTile.refresh(OverlayService.this);
                }
                getSystemService(NotificationManager.class).notify(1, notification());
            }
            handler.postDelayed(this, 500);
        }
    };

    @Override
    public IBinder onBind(Intent i) {
        return null;
    }

    /** 電量與充電狀態（讀不到時 -1）。 */
    private void readBattery() {
        android.os.BatteryManager bm = getSystemService(android.os.BatteryManager.class);
        if (bm == null) {
            batteryPct = -1;
            return;
        }
        int pct = bm.getIntProperty(android.os.BatteryManager.BATTERY_PROPERTY_CAPACITY);
        batteryPct = pct >= 0 && pct <= 100 ? pct : -1;
        charging = bm.isCharging();
    }

    /** 通知的動作、快速設定那一格：常亮這一次的開關反過來（下一次輪詢套到視窗上）。 */
    /** 通知上顯示的本首微調（變了才重發通知） */
    long nudgeMs;

    void toggleKeep() {
        nativeKeepToggle();
        handler.removeCallbacks(poll);
        handler.post(poll);
    }

    /** 深色模式、強調色換了：系統色跟著換（設定檔下次改了、或重開浮動歌詞時用上）。 */
    @Override
    public void onConfigurationChanged(android.content.res.Configuration c) {
        super.onConfigurationChanged(c);
        nativeSystemColors(systemColors(this));
    }

    /**
     * 系統的三個顏色（樣式包的 system:window／system:text／system:highlight；PC 版照 Windows 的系統色）。
     * Android 12 起照系統的配色（深色模式、桌布取色的強調色），之前的版本照深淺色給黑白與固定的藍。
     */
    static String systemColors(android.content.Context c) {
        boolean night = (c.getResources().getConfiguration().uiMode
                & android.content.res.Configuration.UI_MODE_NIGHT_MASK)
                == android.content.res.Configuration.UI_MODE_NIGHT_YES;
        int window;
        int text;
        int accent;
        if (Build.VERSION.SDK_INT >= 31) {
            window = c.getColor(night ? android.R.color.system_neutral1_900 : android.R.color.system_neutral1_10);
            text = c.getColor(night ? android.R.color.system_neutral1_10 : android.R.color.system_neutral1_900);
            accent = c.getColor(night ? android.R.color.system_accent1_200 : android.R.color.system_accent1_600);
        } else {
            window = night ? 0xff000000 : 0xffffffff;
            text = night ? 0xffffffff : 0xff000000;
            accent = 0xff1a73e8;
        }
        return String.format(Locale.ROOT, "#%06x,#%06x,#%06x",
                window & 0xffffff, text & 0xffffff, accent & 0xffffff);
    }

    @Override
    public void onCreate() {
        super.onCreate();
        java.io.File dir = getExternalFilesDir(null);
        nativeInit(dir == null ? "" : dir.getAbsolutePath(), Locale.getDefault().toLanguageTag());
        nativeSystemColors(systemColors(this));
        goForeground(notification());
        if (!Settings.canDrawOverlays(this)) {
            Log.i(TAG, "浮動歌詞：沒有「顯示在其他應用程式上層」的權限，不顯示");
            stopSelf();
            return;
        }
        if (Build.VERSION.SDK_INT >= 31) {
            android.hardware.input.InputManager im = getSystemService(android.hardware.input.InputManager.class);
            passAlpha = Math.min(0.8f, im.getMaximumObscuringOpacityForTouch());
        }
        // App 正顯示自己的歌詞時藏起來（只收自己這個 App 的廣播）
        IntentFilter f = new IntentFilter(ACTION_APP_SCREEN);
        if (Build.VERSION.SDK_INT >= 33) {
            registerReceiver(appScreen, f, Context.RECEIVER_NOT_EXPORTED);
        } else {
            registerReceiver(appScreen, f);
        }
        receiving = true;
        wm = getSystemService(WindowManager.class);
        DisplayMetrics dm = getResources().getDisplayMetrics();
        final float density = dm.density;
        view = new TextureView(this);
        view.setOpaque(false);
        view.setSurfaceTextureListener(new TextureView.SurfaceTextureListener() {
            @Override
            public void onSurfaceTextureAvailable(SurfaceTexture st, int w, int h) {
                attach(st, w, h, density);
            }

            @Override
            public void onSurfaceTextureSizeChanged(SurfaceTexture st, int w, int h) {
                attach(st, w, h, density);
            }

            @Override
            public boolean onSurfaceTextureDestroyed(SurfaceTexture st) {
                nativeDetach();
                if (surface != null) {
                    surface.release();
                    surface = null;
                }
                return true;
            }

            @Override
            public void onSurfaceTextureUpdated(SurfaceTexture st) {
            }
        });
        // 互動模式的觸控（design/player §5.4 D、§5.7 D-1）：左右邊各 24dp 是把手（拖了改寬度，高度照內容）、中間拖了移動、
        // 兩指捏合改整體字級（放開時存）、點兩下回到穿透
        final int grip = Math.round(24 * density);
        final int minW = Math.round(160 * density);
        final android.view.ScaleGestureDetector pinch = new android.view.ScaleGestureDetector(this,
                new android.view.ScaleGestureDetector.SimpleOnScaleGestureListener() {
                    float factor;
                    int base;
                    int shown;

                    @Override
                    public boolean onScaleBegin(android.view.ScaleGestureDetector d) {
                        factor = 1f;
                        base = nativeFontScale();
                        shown = base;
                        return true;
                    }

                    @Override
                    public boolean onScale(android.view.ScaleGestureDetector d) {
                        factor *= d.getScaleFactor();
                        int p = Math.max(50, Math.min(200, Math.round(base * factor / 5f) * 5));
                        if (p != shown) {
                            shown = p;
                            nativeScalePreview(p);
                        }
                        return true;
                    }

                    @Override
                    public void onScaleEnd(android.view.ScaleGestureDetector d) {
                        if (shown != base) {
                            nativeSaveScale(shown);
                        }
                    }
                });
        final android.view.GestureDetector taps = new android.view.GestureDetector(this,
                new android.view.GestureDetector.SimpleOnGestureListener() {
                    @Override
                    public boolean onDoubleTap(MotionEvent e) {
                        setInteractive(false);
                        return true;
                    }
                });
        view.setOnTouchListener(new View.OnTouchListener() {
            static final int MOVE = 0;
            static final int LEFT = 1;
            static final int RIGHT = 2;
            float downX;
            float downY;
            int startX;
            int startY;
            int startW;
            int mode;
            /** 這一次碰觸有兩指：不再拖移，放開時也不存位置 */
            boolean pinched;
            /** 這一次碰觸按在時間微調那一組上：整段交給 Slint（不拖移、不算點兩下） */
            boolean nudging;

            @Override
            public boolean onTouch(View v, MotionEvent e) {
                if (!interactive) {
                    return false;
                }
                touchedAt = android.os.SystemClock.elapsedRealtime();
                int act = e.getActionMasked();
                if (act == MotionEvent.ACTION_DOWN) {
                    nudging = nativeNudgeHit(e.getX(), e.getY());
                }
                if (nudging) {
                    int kind = act == MotionEvent.ACTION_DOWN ? 0
                            : act == MotionEvent.ACTION_MOVE ? 1
                            : act == MotionEvent.ACTION_UP ? 2
                            : act == MotionEvent.ACTION_CANCEL ? 3 : -1;
                    if (kind >= 0) {
                        nativeNudgePointer(kind, e.getX(), e.getY());
                    }
                    if (act == MotionEvent.ACTION_UP || act == MotionEvent.ACTION_CANCEL) {
                        nudging = false;
                    }
                    return true;
                }
                pinch.onTouchEvent(e);
                taps.onTouchEvent(e);
                switch (e.getActionMasked()) {
                    case MotionEvent.ACTION_DOWN:
                        downX = e.getRawX();
                        downY = e.getRawY();
                        startX = lp.x;
                        startY = lp.y;
                        startW = v.getWidth();
                        pinched = false;
                        mode = e.getX() < grip ? LEFT : e.getX() > v.getWidth() - grip ? RIGHT : MOVE;
                        return true;
                    case MotionEvent.ACTION_POINTER_DOWN:
                        pinched = true;
                        return true;
                    case MotionEvent.ACTION_MOVE:
                        if (pinched || pinch.isInProgress()) {
                            return true;
                        }
                        int dx = (int) (e.getRawX() - downX);
                        if (mode == MOVE) {
                            lp.x = Math.max(0, Math.min(Math.max(0, screenW - startW), startX + dx));
                            lp.y = startY + (int) (e.getRawY() - downY);
                        } else if (mode == RIGHT) {
                            lp.width = Math.max(minW, Math.min(screenW - startX, startW + dx));
                        } else {
                            int x = Math.max(0, Math.min(startX + startW - minW, startX + dx));
                            lp.width = startX + startW - x;
                            lp.x = x;
                        }
                        wm.updateViewLayout(view, lp);
                        return true;
                    case MotionEvent.ACTION_UP:
                        if (pinched) {
                            return true;
                        }
                        // 拖完記住位置（螢幕高度的千分比：轉向後照比例放）；改過寬度記左邊與寬度（螢幕寬度的千分比）
                        if (screenH > 0) {
                            nativeSaveY(Math.max(0, Math.min(1000, lp.y * 1000 / screenH)));
                        }
                        if (screenW > 0 && (mode != MOVE || lp.width != WindowManager.LayoutParams.MATCH_PARENT)) {
                            int w = lp.width == WindowManager.LayoutParams.MATCH_PARENT ? screenW : lp.width;
                            nativeSaveBox(Math.max(0, Math.min(1000, lp.x * 1000 / screenW)),
                                    Math.max(100, Math.min(1000, w * 1000 / screenW)));
                        }
                        return true;
                    default:
                        return true;
                }
            }
        });
        // 預設：螢幕寬、約 1/5 螢幕高、放在下半部（之後照內容的寬高、記住拖過的位置）
        lp = new WindowManager.LayoutParams(
                WindowManager.LayoutParams.MATCH_PARENT,
                Math.max(dm.heightPixels, dm.widthPixels) / 5,
                WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE | WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
                        | WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN
                        | WindowManager.LayoutParams.FLAG_HARDWARE_ACCELERATED,
                PixelFormat.TRANSLUCENT);
        lp.gravity = Gravity.TOP | Gravity.START;
        screenH = dm.heightPixels;
        screenW = dm.widthPixels;
        boxGeneration = nativeBoxGeneration();
        nativeContrast(KarastellaActivity.highContrast(this));
        placeWindow();
        pass = nativePassThrough();
        userAlpha = nativeOpacity() / 100f;
        applyFlags();
        keepSwitch = nativeKeepSwitch();
        wm.addView(view, lp);
        added = true;
        running = this;
        KeepAwakeTile.refresh(this);
        handler.postDelayed(poll, 500);
        Log.i(TAG, "浮動歌詞：視窗加上了（穿透、不透明度 " + passAlpha + "）");
    }

    private Notification notification() {
        NotificationManager nm = getSystemService(NotificationManager.class);
        String title = nativeTr("浮動歌詞");
        nm.createNotificationChannel(new NotificationChannel("overlay", title, NotificationManager.IMPORTANCE_LOW));
        PendingIntent toggle = PendingIntent.getService(this, 1,
                new Intent(this, OverlayService.class).setAction(ACTION_TOGGLE), PendingIntent.FLAG_IMMUTABLE);
        PendingIntent stop = PendingIntent.getService(this, 2,
                new Intent(this, OverlayService.class).setAction(ACTION_STOP), PendingIntent.FLAG_IMMUTABLE);
        PendingIntent open = PendingIntent.getActivity(this, 3,
                new Intent(this, KarastellaActivity.class), PendingIntent.FLAG_IMMUTABLE);
        PendingIntent keep = PendingIntent.getService(this, 5,
                new Intent(this, OverlayService.class).setAction(ACTION_KEEP), PendingIntent.FLAG_IMMUTABLE);
        Notification.Builder b = new Notification.Builder(this, "overlay")
                .setContentTitle(title)
                .setContentText(nativeTr("浮動歌詞顯示中"))
                .setSmallIcon(android.R.drawable.ic_media_play)
                .setContentIntent(open)
                .setOngoing(true)
                .addAction(new Notification.Action.Builder(null, nativeTr("互動模式"), toggle).build())
                // 螢幕常亮：顯示目前的開關（同快速設定那一格），按了反過來、只影響這一次（§5.1、§5.7 A-2）
                .addAction(new Notification.Action.Builder(null,
                        nativeTr(nativeKeepSwitch() ? "螢幕常亮：開" : "螢幕常亮：關"), keep).build())
                .addAction(new Notification.Action.Builder(null, nativeTr("關閉"), stop).build());
        // 改選歌詞：直接開 App（服務在背景時不能自己開畫面），把這首交給設定頁列出全部的候選
        String song = nativeNowSong();
        PendingIntent choose = null;
        if (song != null && !song.isEmpty()) {
            choose = PendingIntent.getActivity(this, 4,
                    new Intent(this, KarastellaActivity.class).putExtra(KarastellaActivity.EXTRA_CHOOSE, song),
                    PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        }
        // （PV-479）：通知最多顯示 3 個動作——−50 ms、＋50 ms、改選歌詞放在展開後的通知內容裡
        String nudge = nativeNudgeText();
        int layout = getResources().getIdentifier("karastella_notif_nudge", "layout", getPackageName());
        if (layout != 0) {
            android.widget.RemoteViews rv = new android.widget.RemoteViews(getPackageName(), layout);
            rv.setTextViewText(resId("karastella_nudge_text"), nativeTr("浮動歌詞顯示中") + "・" + nudge);
            rv.setTextViewText(resId("karastella_nudge_minus"), "\u221250 ms");
            rv.setTextViewText(resId("karastella_nudge_plus"), "+50 ms");
            rv.setOnClickPendingIntent(resId("karastella_nudge_minus"), PendingIntent.getService(this, 6,
                    new Intent(this, OverlayService.class).setAction(ACTION_NUDGE_MINUS), PendingIntent.FLAG_IMMUTABLE));
            rv.setOnClickPendingIntent(resId("karastella_nudge_plus"), PendingIntent.getService(this, 7,
                    new Intent(this, OverlayService.class).setAction(ACTION_NUDGE_PLUS), PendingIntent.FLAG_IMMUTABLE));
            if (choose != null) {
                rv.setTextViewText(resId("karastella_nudge_choose"), nativeTr("改選歌詞"));
                rv.setOnClickPendingIntent(resId("karastella_nudge_choose"), choose);
            } else {
                rv.setViewVisibility(resId("karastella_nudge_choose"), View.GONE);
            }
            b.setContentText(nativeTr("浮動歌詞顯示中") + "・" + nudge)
                    .setStyle(new Notification.DecoratedCustomViewStyle())
                    .setCustomBigContentView(rv);
        } else if (choose != null) {
            // 版面找不到（不該發生）：照舊當第 4 個動作（系統可能不顯示）
            b.addAction(new Notification.Action.Builder(null, nativeTr("改選歌詞"), choose).build());
        }
        return b.build();
    }

    /** 資源的 id（照名字找；這個專案不產生 R 類別） */
    private int resId(String name) {
        return getResources().getIdentifier(name, "id", getPackageName());
    }

    private void goForeground(Notification n) {
        if (Build.VERSION.SDK_INT >= 34) {
            startForeground(1, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE);
        } else {
            startForeground(1, n);
        }
    }

    @Override
    public int onStartCommand(Intent i, int flags, int id) {
        String a = i == null ? null : i.getAction();
        touchedAt = android.os.SystemClock.elapsedRealtime();
        if (i != null && i.hasExtra(EXTRA_HIDDEN)) {
            setHiddenByApp(i.getBooleanExtra(EXTRA_HIDDEN, false));
        }
        if (ACTION_TOGGLE.equals(a) && added) {
            setInteractive(!interactive);
        } else if (ACTION_KEEP.equals(a) && added) {
            toggleKeep();
        } else if (ACTION_NUDGE_MINUS.equals(a) && added) {
            nativeNudge(0);
            handler.removeCallbacks(poll);
            handler.postDelayed(poll, 150);
        } else if (ACTION_NUDGE_PLUS.equals(a) && added) {
            nativeNudge(1);
            handler.removeCallbacks(poll);
            handler.postDelayed(poll, 150);
        } else if (ACTION_STOP.equals(a)) {
            // 通知列的「關閉」：設定也改回關（下次開 App 不再自動打開）
            nativeDisable();
            stopSelf();
        }
        return START_NOT_STICKY;
    }

    private void attach(SurfaceTexture st, int w, int h, float density) {
        if (surface != null) {
            nativeDetach();
            surface.release();
        }
        surface = new Surface(st);
        nativeAttach(surface, w, h, density);
    }

    /** 照互動模式與穿透設定改旗標與不透明度：互動模式＝收觸控、1.0（看得清楚把手）；不穿透＝收觸控、設定的不透明度；
     *  穿透＝FLAG_NOT_TOUCHABLE、設定的不透明度但不超過系統上限（Android 12 起點得穿過去的視窗最多 80%）。
     *  App 正顯示自己的歌詞時整個透明、不收觸控。 */
    private void applyFlags() {
        if (hiddenByApp) {
            lp.flags |= WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE;
            lp.alpha = 0f;
        } else if (interactive) {
            lp.flags &= ~WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE;
            lp.alpha = 1.0f;
        } else if (!pass) {
            lp.flags &= ~WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE;
            lp.alpha = userAlpha;
        } else {
            lp.flags |= WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE;
            lp.alpha = Math.min(passAlpha, userAlpha);
        }
    }

    /** 照記住的位置與寬度擺（沒有記的照預設：螢幕寬、上緣在五分之三的高度）。 */
    private void placeWindow() {
        int saved = nativeSavedY();
        lp.y = saved >= 0 ? screenH * saved / 1000 : screenH * 3 / 5;
        // 拖把手改過寬度：照記住的左邊與寬度（螢幕寬度的千分比；轉向後照比例放）
        int sw = nativeSavedW();
        if (sw > 0) {
            int sx = Math.max(0, nativeSavedX());
            float density = getResources().getDisplayMetrics().density;
            lp.width = Math.max(Math.round(160 * density), screenW * sw / 1000);
            lp.x = Math.min(screenW * sx / 1000, Math.max(0, screenW - lp.width));
        } else {
            lp.width = WindowManager.LayoutParams.MATCH_PARENT;
            lp.x = 0;
        }
    }

    private void setHiddenByApp(boolean h) {
        if (h == hiddenByApp) {
            return;
        }
        hiddenByApp = h;
        Log.i(TAG, h ? "浮動歌詞：App 正顯示歌詞，藏起來" : "浮動歌詞：離開 App 的歌詞畫面，出現");
        if (added) {
            applyFlags();
            wm.updateViewLayout(view, lp);
        }
    }

    private void setInteractive(boolean on) {
        interactive = on;
        touchedAt = android.os.SystemClock.elapsedRealtime();
        applyFlags();
        wm.updateViewLayout(view, lp);
        nativeInteractive(on);
        Log.i(TAG, "浮動歌詞：互動模式 " + on + "（不透明度 " + lp.alpha + "）");
    }

    @Override
    public void onDestroy() {
        handler.removeCallbacks(poll);
        if (receiving) {
            unregisterReceiver(appScreen);
            receiving = false;
        }
        if (running == this) {
            running = null;
        }
        KeepAwakeTile.refresh(this);
        if (added) {
            wm.removeView(view);
            added = false;
        }
        nativeDetach();
        Log.i(TAG, "浮動歌詞：服務結束");
        super.onDestroy();
    }
}
