package io.github.karastella;

import android.app.NativeActivity;
import android.content.ClipData;
import android.content.Intent;
import android.net.Uri;
import android.provider.DocumentsContract;
import android.os.Parcelable;
import android.media.AudioDeviceInfo;
import android.media.AudioManager;
import android.util.Log;
import android.os.Build;
import android.view.Display;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.View;
import android.view.WindowManager;
import android.view.ViewGroup;
import android.view.inputmethod.InputMethodManager;
import java.io.File;
import java.util.ArrayList;

/**
 * Android 的主畫面（NativeActivity 加一層）：
 * NativeActivity 收不到選檔畫面的結果（onActivityResult 不會轉給原生端），所以只加這一層：
 * 叫出系統的選檔畫面（ACTION_OPEN_DOCUMENT，可以一次選好幾個檔）、把選好的網址交給 Rust 端；
 * App 開著時再從檔案 App「分享到」或「用 Karastella 開啟」送來的檔（singleTask 會走 onNewIntent）也一樣交出去。
 * 讀檔、存檔都在 Rust 端（經核心的沙箱閘門），這裡不碰檔案內容。
 */
public class KarastellaActivity extends NativeActivity {
    /** 畫面表面與播放中要的影格率（0＝沒有偏好；PV-429）：表面重建時照這個再設一次。 */
    private Surface surf;
    private float wantRate = 0f;

    @Override
    public void surfaceCreated(SurfaceHolder holder) {
        super.surfaceCreated(holder);
        surf = holder.getSurface();
        applyFrameRate();
    }

    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
        super.surfaceChanged(holder, format, width, height);
        surf = holder.getSurface();
        applyFrameRate();
    }

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {
        surf = null;
        super.surfaceDestroyed(holder);
    }

    /** 表面上的影格率（Android 11 起；系統的智慧更新率對它比對視窗屬性更會照做）。 */
    private void applyFrameRate() {
        if (Build.VERSION.SDK_INT >= 30 && surf != null && surf.isValid()) {
            try {
                surf.setFrameRate(wantRate, Surface.FRAME_RATE_COMPATIBILITY_FIXED_SOURCE);
            } catch (RuntimeException e) {
                Log.w("Karastella", "更新率：表面不收 " + e);
            }
        }
    }
    private static final int PICK = 0x4b54;
    /** 選歌詞資料夾。 */
    private static final int PICK_TREE = 0x4b56;
    /** 選好的歌詞資料夾（等 Rust 端拿；null＝沒有；空字串＝取消了）。 */
    private String treeReady;
    /** 浮動歌詞通知列「改選歌詞」帶來的這首（JSON）。 */
    static final String EXTRA_CHOOSE = "io.github.karastella.CHOOSE";
    private String chooseReady;
    private boolean chooseStartChecked;
    /** 存備份檔（系統的「儲存到…」）。 */
    private static final int SAVE = 0x4b57;
    /** 要存出去的檔（App 資料夾裡；存完由 Rust 端刪）。 */
    private String saveFrom;
    /** 存好了沒（等 Rust 端拿；null＝還沒有結果）：ok（後面接檔名）、cancel、error（後面接原因），中間是 tab。 */
    private String saveReady;
    private final Object lock = new Object();
    /** 等 Rust 端拿的網址（null＝沒有；空陣列＝取消了）。 */
    private Uri[] ready;
    /** 選檔畫面開著（不重複開）。 */
    private boolean picking;

    /** Rust 端呼叫（任何執行緒）：叫出系統的選檔畫面。已經開著時不再開，回 false。 */
    public boolean pickFiles() {
        return pick("Music", true);
    }

    /** Rust 端呼叫：同上，從「下載」開始、只選一個（還原備份）。 */
    public boolean pickOne() {
        return pick("Download", false);
    }

    /** Rust 端呼叫：這台裝置的型號（備份的清單記著，還原時看是不是同一台）。 */
    public String deviceModel() {
        return android.os.Build.MODEL;
    }

    private boolean pick(final String start, final boolean multiple) {
        synchronized (lock) {
            if (picking) {
                return false;
            }
            picking = true;
        }
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT);
                i.addCategory(Intent.CATEGORY_OPENABLE);
                i.setType("*/*");
                i.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, multiple);
                // 從「Music」開始（沒有這個資料夾時系統照它自己的起點，PV-311）
                i.putExtra(DocumentsContract.EXTRA_INITIAL_URI, primary(start));
                try {
                    startActivityForResult(i, PICK);
                } catch (RuntimeException e) {
                    synchronized (lock) {
                        picking = false;
                        ready = new Uri[0];
                    }
                }
            }
        });
        return true;
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == PICK_TREE) {
            String got = "";
            if (resultCode == RESULT_OK && data != null && data.getData() != null) {
                Uri tree = data.getData();
                try {
                    // 授權記住（重開機、重開 App 之後還讀得到）
                    getContentResolver().takePersistableUriPermission(tree, Intent.FLAG_GRANT_READ_URI_PERMISSION);
                    got = tree.toString();
                } catch (SecurityException e) {
                    Log.i("Karastella", "歌詞資料夾的授權記不住：" + e);
                }
            }
            synchronized (lock) {
                treeReady = got;
            }
            return;
        }
        if (requestCode == SAVE) {
            final Uri to = resultCode == RESULT_OK && data != null ? data.getData() : null;
            if (to == null) {
                saved("cancel");
            } else {
                copyOut(to, false);
            }
            return;
        }
        if (requestCode != PICK) {
            return;
        }
        ArrayList<Uri> out = new ArrayList<Uri>();
        if (resultCode == RESULT_OK && data != null) {
            collect(data, out);
        }
        synchronized (lock) {
            picking = false;
            ready = out.toArray(new Uri[0]);
        }
    }

    private void saved(String what) {
        synchronized (lock) {
            saveReady = what;
        }
    }

    /**
     * Rust 端呼叫：把 App 資料夾裡做好的檔（path）存出去，建議的檔名是 name。電視（downloads）沒有選位置的畫面：
     * 直接存到「下載」的 Karastella 資料夾，不需要權限，移除 App 也不會刪掉。結果用 takeSaved 拿。
     */
    public void saveFile(final String path, final String name, final boolean downloads) {
        synchronized (lock) {
            saveFrom = path;
            saveReady = null;
        }
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                try {
                    if (downloads) {
                        android.content.ContentValues v = new android.content.ContentValues();
                        v.put(android.provider.MediaStore.MediaColumns.DISPLAY_NAME, name);
                        v.put(android.provider.MediaStore.MediaColumns.MIME_TYPE, "application/octet-stream");
                        v.put(android.provider.MediaStore.MediaColumns.RELATIVE_PATH, "Download/Karastella");
                        // 寫完之前別的 App 看不到
                        v.put(android.provider.MediaStore.MediaColumns.IS_PENDING, 1);
                        Uri to = getContentResolver().insert(
                                android.provider.MediaStore.Downloads.EXTERNAL_CONTENT_URI, v);
                        if (to == null) {
                            saved("error\tno place");
                        } else {
                            copyOut(to, true);
                        }
                        return;
                    }
                    Intent i = new Intent(Intent.ACTION_CREATE_DOCUMENT);
                    i.addCategory(Intent.CATEGORY_OPENABLE);
                    i.setType("application/octet-stream");
                    i.putExtra(Intent.EXTRA_TITLE, name);
                    i.putExtra(DocumentsContract.EXTRA_INITIAL_URI, primary("Download"));
                    startActivityForResult(i, SAVE);
                } catch (RuntimeException e) {
                    saved("error\t" + e);
                }
            }
        });
    }

    /** 在背景把 saveFrom 複製到 to；失敗時把寫到一半的刪掉。 */
    private void copyOut(final Uri to, final boolean pending) {
        final String from;
        synchronized (lock) {
            from = saveFrom;
        }
        new Thread("save-out") {
            @Override
            public void run() {
                android.content.ContentResolver r = getContentResolver();
                String name = null;
                try (java.io.InputStream in = new java.io.FileInputStream(from);
                        java.io.OutputStream out = openToReplace(r, to)) {
                    if (out == null) {
                        throw new java.io.IOException("no stream");
                    }
                    byte[] buf = new byte[1 << 16];
                    long total = 0;
                    for (int n = in.read(buf); n >= 0; n = in.read(buf)) {
                        out.write(buf, 0, n);
                        total += n;
                    }
                    out.flush();
                    cutTail(out, total);
                } catch (java.io.IOException | RuntimeException e) {
                    remove(r, to, pending);
                    saved("error\t" + e);
                    return;
                }
                // 還標著「寫入中」的檔，別的 App 看不到、過幾天系統會刪掉：改不過來就是沒有存好
                if (pending) {
                    try {
                        android.content.ContentValues v = new android.content.ContentValues();
                        v.put(android.provider.MediaStore.MediaColumns.IS_PENDING, 0);
                        if (r.update(to, v, null, null) != 1) {
                            throw new IllegalStateException("still pending");
                        }
                    } catch (RuntimeException e) {
                        remove(r, to, true);
                        saved("error\t" + e);
                        return;
                    }
                }
                try {
                    // 同名時系統會加編號：照實際的名稱回報
                    try (android.database.Cursor c = r.query(to, new String[] {android.provider.OpenableColumns.DISPLAY_NAME},
                            null, null, null)) {
                        if (c != null && c.moveToFirst()) {
                            name = c.getString(0);
                        }
                    }
                } catch (RuntimeException e) {
                    Log.w("Karastella", "存檔：" + e);
                }
                saved("ok\t" + (name == null ? "" : name));
            }
        }.start();
    }

    /**
     * 打開來整個換掉。「w」截不截斷由提供者決定（「下載」常常不截斷）：選同名的舊檔覆寫、新的比較小時，後面會留著舊檔的
     * 尾巴。不認得「wt」的提供者才用「w」。
     */
    private static java.io.OutputStream openToReplace(android.content.ContentResolver r, Uri to) throws java.io.IOException {
        try {
            return r.openOutputStream(to, "wt");
        } catch (java.io.IOException | RuntimeException e) {
            Log.w("Karastella", "存檔：不認得 wt（" + e + "）");
            return r.openOutputStream(to, "w");
        }
    }

    /** 保險：寫完之後把多出來的截掉；不是一般檔案時做不到，略過。 */
    private static void cutTail(java.io.OutputStream out, long size) {
        if (out instanceof java.io.FileOutputStream) {
            try {
                java.nio.channels.FileChannel c = ((java.io.FileOutputStream) out).getChannel();
                if (c.size() > size) {
                    c.truncate(size);
                }
            } catch (java.io.IOException | RuntimeException e) {
                Log.w("Karastella", "存檔：截不短：" + e);
            }
        }
    }

    private static void remove(android.content.ContentResolver r, Uri u, boolean pending) {
        try {
            if (pending) {
                r.delete(u, null, null);
            } else {
                DocumentsContract.deleteDocument(r, u);
            }
        } catch (java.io.IOException | RuntimeException e) {
            Log.w("Karastella", "寫到一半的檔刪不掉：" + e);
        }
    }

    /** Rust 端呼叫：存好了沒；拿了就清掉。還沒有結果時 null。 */
    public String takeSaved() {
        synchronized (lock) {
            String s = saveReady;
            saveReady = null;
            return s;
        }
    }

    /** App 正顯示自己的歌詞（播放畫面、打點；`[overlay] android_in_app`）：浮動歌詞藏起來。 */
    private volatile boolean overlayHidden;

    /**
     * Rust 端呼叫：App 是不是正顯示自己的歌詞（在播放畫面時藏起浮動歌詞、離開就出現）。
     * 送給浮動歌詞的服務（廣播；服務沒開時沒人收，不會把它打開）。
     */
    public void overlayHidden(boolean hidden) {
        overlayHidden = hidden;
        sendBroadcast(new Intent(OverlayService.ACTION_APP_SCREEN)
                .setPackage(getPackageName())
                .putExtra(OverlayService.EXTRA_HIDDEN, hidden));
    }

    /**
     * Rust 端呼叫：打開或關掉浮動歌詞（OverlayService）。還沒有「顯示在其他應用程式上層」的權限時帶使用者去系統設定，
     * 回 false（使用者開好之後再按一次）。Android 13 起通知列要通知權限才看得到，順便問一次。
     */
    public boolean overlay(final boolean on) {
        Intent i = new Intent(this, OverlayService.class);
        // 打開的那一刻 App 若正顯示自己的歌詞，浮動歌詞一開始就藏著（overlayHidden）
        i.putExtra(OverlayService.EXTRA_HIDDEN, overlayHidden);
        if (!on) {
            stopService(i);
            return true;
        }
        if (!android.provider.Settings.canDrawOverlays(this)) {
            runOnUiThread(new Runnable() {
                @Override
                public void run() {
                    startActivity(new Intent(android.provider.Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
                            Uri.parse("package:" + getPackageName())));
                }
            });
            return false;
        }
        if (android.os.Build.VERSION.SDK_INT >= 33
                && checkSelfPermission("android.permission.POST_NOTIFICATIONS") != android.content.pm.PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[] {"android.permission.POST_NOTIFICATIONS"}, 0x4b55);
        }
        startForegroundService(i);
        return true;
    }

    /**
     * Rust 端呼叫：有沒有「通知存取」（讀別的音樂 App 的媒體工作階段，MediaListener）。沒有時帶使用者去系統設定，回 false。
     */
    /**
     * Rust 端呼叫：有沒有「所有檔案存取權」（直接讀音樂與歌詞，懶人版）。沒有且 ask 時帶使用者去系統設定。
     */
    public boolean allFilesAccess(boolean ask) {
        if (android.os.Environment.isExternalStorageManager()) {
            return true;
        }
        if (ask) {
            runOnUiThread(new Runnable() {
                @Override
                public void run() {
                    try {
                        startActivity(new Intent(android.provider.Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                                Uri.parse("package:" + getPackageName())));
                    } catch (RuntimeException e) {
                        try {
                            startActivity(new Intent(android.provider.Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION));
                        } catch (RuntimeException e2) {
                            Log.w("Karastella", "allFilesAccess: " + e2);
                        }
                    }
                }
            });
        }
        return false;
    }

    /** Rust 端呼叫：有沒有「顯示在其他應用程式上層」（不帶去設定；設定頁的開關照實際狀態用）。 */
    public boolean overlayGranted() {
        return android.provider.Settings.canDrawOverlays(this);
    }

    /** Rust 端呼叫：有沒有「通知存取」（不帶去設定；設定頁的開關照實際狀態用）。 */
    public boolean mediaAccessGranted() {
        android.app.NotificationManager nm = getSystemService(android.app.NotificationManager.class);
        return nm != null && nm.isNotificationListenerAccessGranted(
                new android.content.ComponentName(this, MediaListener.class));
    }

    public boolean mediaAccess() {
        final android.content.ComponentName me = new android.content.ComponentName(this, MediaListener.class);
        android.app.NotificationManager nm = getSystemService(android.app.NotificationManager.class);
        if (nm != null && nm.isNotificationListenerAccessGranted(me)) {
            return true;
        }
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                Intent i = new Intent(android.provider.Settings.ACTION_NOTIFICATION_LISTENER_DETAIL_SETTINGS);
                i.putExtra(android.provider.Settings.EXTRA_NOTIFICATION_LISTENER_COMPONENT_NAME, me.flattenToString());
                try {
                    startActivity(i);
                } catch (RuntimeException e) {
                    try {
                        startActivity(new Intent(android.provider.Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS));
                    } catch (RuntimeException e2) {
                        Log.w("Karastella", "mediaAccess: " + e2);
                    }
                }
            }
        });
        return false;
    }

    /** 內部儲存空間（primary）底下某個資料夾的文件網址（選檔、選資料夾畫面的起點）。 */
    private static Uri primary(String path) {
        return DocumentsContract.buildDocumentUri("com.android.externalstorage.documents", "primary:" + path);
    }

    /** Rust 端呼叫：叫出系統的選資料夾（歌詞資料夾）。結果用 takeLyricsFolder 拿。 */
    public void pickLyricsFolder() {
        // 從「karastella_lyrics」開始（使用者放歌詞的地方；點「使用這個資料夾」就好，PV-311）
        pickFolder("karastella_lyrics");
    }

    /**
     * Rust 端呼叫：叫出系統的選資料夾，從內部儲存的 initial 開始（選歌的「加入資料夾」從 Music；android-flows §4.1）。
     * 結果用 takeLyricsFolder 拿。
     */
    public void pickFolder(final String initial) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                try {
                    Intent t = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
                    t.putExtra(DocumentsContract.EXTRA_INITIAL_URI, primary(initial));
                    startActivityForResult(t, PICK_TREE);
                } catch (RuntimeException e) {
                    synchronized (lock) {
                        treeReady = "";
                    }
                }
            }
        });
    }

    /** Rust 端每隔一下呼叫：選好的資料夾網址（取消＝空字串），沒有回 null。 */
    public String takeLyricsFolder() {
        synchronized (lock) {
            String r = treeReady;
            treeReady = null;
            return r;
        }
    }

    /**
     * Rust 端呼叫（任何執行緒）：走訪授權過的資料夾，回傳每個檔一行「相對路徑\t大小\t網址」。不限層數與檔數（同一個資料夾只走一次）；
     * 只列檔名，不讀內容（要哪個檔由 Rust 決定，再用 readDocument 讀）。讀不了（授權沒了）回 null。
     */
    public String listTree(String treeUri) {
        try {
            Uri tree = Uri.parse(treeUri);
            String root = android.provider.DocumentsContract.getTreeDocumentId(tree);
            // 每個資料夾問一次系統，一次要好幾毫秒：幾條執行緒一起問
            java.util.Set<String> seen = java.util.concurrent.ConcurrentHashMap.newKeySet();
            seen.add(root);
            java.util.concurrent.ExecutorService pool = java.util.concurrent.Executors.newFixedThreadPool(4);
            java.util.concurrent.LinkedBlockingQueue<Object[]> done = new java.util.concurrent.LinkedBlockingQueue<>();
            String[] cols = {
                android.provider.DocumentsContract.Document.COLUMN_DOCUMENT_ID,
                android.provider.DocumentsContract.Document.COLUMN_DISPLAY_NAME,
                android.provider.DocumentsContract.Document.COLUMN_MIME_TYPE,
                android.provider.DocumentsContract.Document.COLUMN_SIZE,
            };
            try {
                java.util.TreeMap<String, String> lines = new java.util.TreeMap<>();
                pool.execute(() -> done.add(oneFolder(tree, root, "", cols)));
                int waiting = 1;
                while (waiting > 0) {
                    Object[] got = done.take();
                    waiting--;
                    // 選的那個資料夾讀不了＝授權沒了；更深的讀不了就略過
                    if (got[0] == null) {
                        if ("".equals(got[1])) {
                            return null;
                        }
                        continue;
                    }
                    @SuppressWarnings("unchecked")
                    java.util.List<String[]> rows = (java.util.List<String[]>) got[0];
                    for (String[] r : rows) {
                        if (r[2] != null) {
                            lines.put(r[1], r[2]);
                        } else if (seen.add(r[0])) {
                            waiting++;
                            pool.execute(() -> done.add(oneFolder(tree, r[0], r[1], cols)));
                        }
                    }
                }
                StringBuilder out = new StringBuilder();
                for (java.util.Map.Entry<String, String> e : lines.entrySet()) {
                    out.append(e.getKey()).append('\t').append(e.getValue()).append('\n');
                }
                return out.toString();
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                return null;
            } finally {
                pool.shutdownNow();
            }
        } catch (RuntimeException e) {
            Log.i("Karastella", "歌詞資料夾讀不了：" + e);
            return null;
        }
    }

    /**
     * 授權資料夾的一層：{每一項 {識別碼, 相對路徑, 檔案的「大小\t網址」（子資料夾是 null）}, 這一層的相對路徑}；讀不了時第一項是 null。
     */
    private Object[] oneFolder(Uri tree, String id, String rel, String[] cols) {
        java.util.List<String[]> rows = new java.util.ArrayList<>();
        Uri kids = android.provider.DocumentsContract.buildChildDocumentsUriUsingTree(tree, id);
        try (android.database.Cursor c = getContentResolver().query(kids, cols, null, null, null)) {
            if (c == null) {
                return new Object[] {null, rel};
            }
            while (c.moveToNext()) {
                String kid = c.getString(0);
                String name = c.getString(1);
                if (name == null || name.contains("\t") || name.contains("\n")) {
                    continue;
                }
                String path = rel.isEmpty() ? name : rel + "/" + name;
                if (android.provider.DocumentsContract.Document.MIME_TYPE_DIR.equals(c.getString(2))) {
                    rows.add(new String[] {kid, path, null});
                } else {
                    long size = c.isNull(3) ? -1 : c.getLong(3);
                    Uri doc = android.provider.DocumentsContract.buildDocumentUriUsingTree(tree, kid);
                    rows.add(new String[] {kid, path, size + "\t" + doc});
                }
            }
            return new Object[] {rows, rel};
        } catch (RuntimeException e) {
            Log.i("Karastella", "資料夾讀不了：" + e);
            return new Object[] {null, rel};
        }
    }

    /** Rust 端呼叫（任何執行緒）：讀一個檔（最多 max 位元組；超過或讀不了回 null）。唯讀，不寫。 */
    public byte[] readDocument(String uri, int max) {
        try (java.io.InputStream in = getContentResolver().openInputStream(Uri.parse(uri))) {
            if (in == null) {
                return null;
            }
            java.io.ByteArrayOutputStream out = new java.io.ByteArrayOutputStream();
            byte[] buf = new byte[65536];
            int n;
            while ((n = in.read(buf)) > 0) {
                if (out.size() + n > max) {
                    return null;
                }
                out.write(buf, 0, n);
            }
            return out.toByteArray();
        } catch (java.io.IOException | RuntimeException e) {
            return null;
        }
    }

    /** 畫面看得到（onStart～onStop 之間）。 */
    private volatile boolean visible = true;

    @Override
    protected void onStart() {
        super.onStart();
        visible = true;
    }

    @Override
    protected void onStop() {
        visible = false;
        super.onStop();
    }

    /**
     * Rust 端每隔一下呼叫（任何執行緒）：畫面看不看得到。切到別的 App、回到桌面、關掉螢幕時是 false
     * （Rust 端照它在背景時暫停；暫定 PV-301）。自己叫出的選檔畫面蓋著時仍算看得到：那是 App 自己的流程，照舊在後面播。
     */
    public boolean uiVisible() {
        synchronized (lock) {
            if (picking) {
                return true;
            }
        }
        return visible;
    }

    /** Rust 端呼叫（任何執行緒）：App 資料夾所在的儲存空間還能用多少位元組（明體包第一次複製前看空間夠不夠）。拿不到回 -1。 */
    public long freeBytes() {
        java.io.File d = getExternalFilesDir(null);
        return d == null ? -1 : d.getUsableSpace();
    }

    /** Rust 端呼叫：在畫面下方跳一則短訊息（Toast；例：選的歌找不到歌詞）。 */
    public void toast(final String text) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                android.widget.Toast.makeText(KarastellaActivity.this, text, android.widget.Toast.LENGTH_LONG).show();
            }
        });
    }

    /** Rust 端呼叫：短的訊息（約 2 秒；返回鍵「再按一次」的提示，PV-414）。 */
    public void toastShort(final String text) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                android.widget.Toast.makeText(KarastellaActivity.this, text, android.widget.Toast.LENGTH_SHORT).show();
            }
        });
    }

    /** Rust 端呼叫（任何執行緒）：把一段文字放進系統剪貼簿（Studio 的複製；design/tablet-adaptation §9 A-2）。成功回 true。 */
    public boolean setClipText(String text) {
        try {
            android.content.ClipboardManager cm =
                (android.content.ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
            if (cm == null) {
                return false;
            }
            cm.setPrimaryClip(ClipData.newPlainText("Karastella", text));
            return true;
        } catch (RuntimeException e) {
            Log.w("Karastella", "setClipText: " + e);
            return false;
        }
    }

    /** Rust 端呼叫：系統剪貼簿第一份的文字；沒有或不是文字回 null。 */
    public String getClipText() {
        try {
            android.content.ClipboardManager cm =
                (android.content.ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
            if (cm == null || !cm.hasPrimaryClip()) {
                return null;
            }
            ClipData c = cm.getPrimaryClip();
            if (c == null || c.getItemCount() == 0) {
                return null;
            }
            CharSequence t = c.getItemAt(0).coerceToText(this);
            return t == null ? null : t.toString();
        } catch (RuntimeException e) {
            Log.w("Karastella", "getClipText: " + e);
            return null;
        }
    }

    /**
     * Rust 啟動時註冊（intent.rs 的 register_back）：Slint 沒人接的返回鍵交給 Rust、回 true——Studio 或對話框疊著時
     * 關最上面那一層，沒有疊時照播放器的返回鍵（一層一層關、最上層連按兩次退到背景）；播放器還沒接好時回 false。
     * 返回鍵的按鍵事件送給畫面上的焦點，焦點不在接返回鍵的地方（疊上來的 Studio、側欄的按鈕）時，系統照預設走到
     * 下面兩個方法、關掉或切走 App。
     */
    private static native boolean nativeBack();

    /** 交給 Rust 處理；還沒註冊（舊的打包）時照系統預設。 */
    private static boolean backToStack() {
        try {
            return nativeBack();
        } catch (UnsatisfiedLinkError e) {
            return false;
        }
    }

    /** Android 13 以前：沒人接的返回鍵走到這裡（預設是關掉 Activity）。 */
    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        if (backToStack()) {
            return;
        }
        super.onBackPressed();
    }

    /**
     * Android 14 起 Slint 用 OnBackInvokedCallback 收返回鍵，沒人接時直接呼叫 finish。
     * 「結束」用的是 finishAndRemoveTask（不經過這裡）。
     */
    @Override
    public void finish() {
        if (backToStack()) {
            return;
        }
        super.finish();
    }

    /**
     * Rust 端呼叫：放掉一個資料夾的永久讀取授權（從來源拿掉加入的資料夾時；PV-469）。授權已經不在也算成功。
     */
    public boolean releaseTree(String tree) {
        try {
            getContentResolver().releasePersistableUriPermission(Uri.parse(tree), Intent.FLAG_GRANT_READ_URI_PERMISSION);
            return true;
        } catch (SecurityException e) {
            // 沒有這個授權（已經放掉、或從沒拿到）：照樣算放掉了
            return true;
        } catch (RuntimeException e) {
            Log.w("Karastella", "資料夾授權放不掉：" + e);
            return false;
        }
    }

    /**
     * Rust 端呼叫：本地時間的 yyyy-MM-dd HH-mm（播放器「＋」存成新清單的名稱，PV-467；
     * 時與分之間用「-」，因為會放進檔名）。Rust 這邊沒有時區資料，照系統的時區由 Java 算。
     */
    public String localStamp() {
        return new java.text.SimpleDateFormat("yyyy-MM-dd HH-mm", java.util.Locale.ROOT)
                .format(new java.util.Date());
    }

    /**
     * Rust 端呼叫：1970 起的秒數 → 本地時間。`dateOnly`＝yyyy-MM-dd；否則照介面語言（BCP 47）的短格式。
     * 時區照系統（Rust 這邊沒有時區資料）。
     */
    public String localText(long secs, String tag, boolean dateOnly) {
        java.text.DateFormat f = dateOnly
                ? new java.text.SimpleDateFormat("yyyy-MM-dd", java.util.Locale.ROOT)
                : java.text.DateFormat.getDateTimeInstance(java.text.DateFormat.SHORT, java.text.DateFormat.SHORT,
                        java.util.Locale.forLanguageTag(tag));
        return f.format(new java.util.Date(secs * 1000L));
    }

    /**
     * Rust 端呼叫：用系統的檔案 App 打開內部儲存空間的一個資料夾。
     * 不在內部儲存空間、在 Android/ 底下（系統不讓檔案 App 看）、或沒有 App 接得了時回 false。
     */
    public boolean openFolder(String path) {
        String root = android.os.Environment.getExternalStorageDirectory().getPath() + "/";
        if (!path.startsWith(root)) {
            return false;
        }
        String rel = path.substring(root.length());
        if (rel.equals("Android") || rel.startsWith("Android/")) {
            return false;
        }
        Intent i = new Intent(Intent.ACTION_VIEW);
        i.setDataAndType(primary(rel), DocumentsContract.Document.MIME_TYPE_DIR);
        i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK);
        try {
            startActivity(i);
            return true;
        } catch (RuntimeException e) {
            Log.w("Karastella", "開不了資料夾：" + e);
            return false;
        }
    }

    /** Rust 端呼叫：最上層連按兩次返回＝退到背景（不關 App，照樣播；PV-414）。 */
    public void toBackground() {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                moveTaskToBack(true);
            }
        });
    }

    /**
     * Rust 端呼叫：Studio 疊上來時藏起狀態列（從頂端往下滑暫時出現）、關掉時放回來（PV-470）。NativeActivity 的畫面
     * 佔滿整個視窗，Studio 的選單列（Slint 內建的 MenuBar，不照安全區留邊）會畫在狀態列底下、點不到。
     * 手機橫放時，三個按鈕的導覽列在旁邊，也疊在畫面上（工具列的「⋮」在它底下）：一起藏，從邊緣滑一下會出現。
     */
    public void setStatusBarHidden(final boolean hidden) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                android.view.WindowInsetsController c = getWindow().getInsetsController();
                if (c == null) {
                    return;
                }
                if (hidden) {
                    c.setSystemBarsBehavior(android.view.WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
                    int bars = android.view.WindowInsets.Type.statusBars();
                    android.view.WindowInsets now = getWindow().getDecorView().getRootWindowInsets();
                    if (now != null) {
                        // 只看左右兩側：在底下的（平板）照舊
                        // 不管現在藏著沒：換語言重開編輯器時，上一次藏的可能還沒放回來
                        android.graphics.Insets tap = now.getInsetsIgnoringVisibility(
                                android.view.WindowInsets.Type.tappableElement());
                        if (tap.left > 0 || tap.right > 0) {
                            bars |= android.view.WindowInsets.Type.navigationBars();
                        }
                    }
                    c.hide(bars);
                } else {
                    c.show(android.view.WindowInsets.Type.systemBars());
                }
            }
        });
    }

    /** Rust 端呼叫：選單的「結束」——關掉浮動歌詞、從最近使用的清單拿掉（Rust 端接著結束自己的迴圈；PV-414）。 */
    public void quitApp() {
        stopService(new Intent(this, OverlayService.class));
        PlaybackService.shutdown(this);
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                finishAndRemoveTask();
            }
        });
    }

    /** Rust 端呼叫：主程式結束了。不是使用者按「結束」、也不是系統收掉的話，畫面留著也不會動，關掉它。 */
    public void loopEnded() {
        if (!isFinishing() && !isDestroyed()) {
            quitApp();
        }
    }

    /**
     * Rust 端呼叫：系統掛上的儲存位置（內部儲存、SD 卡、USB；android-flows §4.1）。JSON 陣列，每個 name（系統的說法，
     * 已照系統語言）、path、primary、removable。查不了時回 "[]"。
     */
    public String storageVolumes() {
        org.json.JSONArray out = new org.json.JSONArray();
        try {
            android.os.storage.StorageManager sm = getSystemService(android.os.storage.StorageManager.class);
            for (android.os.storage.StorageVolume v : sm.getStorageVolumes()) {
                String st = v.getState();
                if (!android.os.Environment.MEDIA_MOUNTED.equals(st)
                        && !android.os.Environment.MEDIA_MOUNTED_READ_ONLY.equals(st)) {
                    continue;
                }
                java.io.File dir = v.getDirectory();
                if (dir == null) {
                    continue;
                }
                org.json.JSONObject o = new org.json.JSONObject();
                o.put("name", nz(v.getDescription(this)));
                o.put("path", dir.getAbsolutePath());
                o.put("primary", v.isPrimary());
                o.put("removable", v.isRemovable());
                out.put(o);
            }
        } catch (RuntimeException | org.json.JSONException e) {
            Log.w("Karastella", "storageVolumes: " + e);
        }
        return out.toString();
    }

    /** openStream 開的讀取串流（編號 → 串流；closeStream 關）。 */
    private static final java.util.HashMap<Integer, java.io.InputStream> streams = new java.util.HashMap<>();
    private static int nextStream = 1;

    /**
     * Rust 端呼叫（任何執行緒）：打開授權過的文件、唯讀，回串流的編號（選歌「你加入的資料夾」播之前複製音檔用；
     * 之後用 readStream 一段一段讀、closeStream 關）。打不開回 -1。
     */
    public int openStream(String uri) {
        try {
            java.io.InputStream in = getContentResolver().openInputStream(Uri.parse(uri));
            if (in == null) {
                return -1;
            }
            synchronized (streams) {
                int h = nextStream++;
                streams.put(h, in);
                return h;
            }
        } catch (java.io.FileNotFoundException | RuntimeException e) {
            Log.i("Karastella", "openStream: " + e);
            return -1;
        }
    }

    /** Rust 端呼叫：從串流讀最多 max 位元組放進 buf（Rust 一路重用同一塊），回讀了幾個；讀完回 0，讀不了回 -1。 */
    public int readStream(int h, byte[] buf, int max) {
        java.io.InputStream in;
        synchronized (streams) {
            in = streams.get(h);
        }
        if (in == null) {
            return -1;
        }
        try {
            return Math.max(0, in.read(buf, 0, Math.min(max, buf.length)));
        } catch (java.io.IOException | RuntimeException e) {
            Log.i("Karastella", "readStream: " + e);
            return -1;
        }
    }

    /** Rust 端呼叫：關掉 openStream 開的串流。 */
    public void closeStream(int h) {
        java.io.InputStream in;
        synchronized (streams) {
            in = streams.remove(h);
        }
        if (in != null) {
            try {
                in.close();
            } catch (java.io.IOException e) {
                Log.i("Karastella", "closeStream: " + e);
            }
        }
    }

    /** 「音樂與音訊」權限的名稱（Android 13 起分開；之前是讀取外部儲存）。 */
    private static String audioPerm() {
        return android.os.Build.VERSION.SDK_INT >= 33
                ? "android.permission.READ_MEDIA_AUDIO" : "android.permission.READ_EXTERNAL_STORAGE";
    }

    /** 系統的權限框開著（要了、還沒回答）：這段時間不算「系統不再問」。 */
    private static volatile boolean audioAsking = false;
    /** 要權限之前系統要不要顯示說明（判斷「不再詢問」用）。 */
    private static volatile boolean audioRationaleBefore = false;

    /**
     * Rust 端呼叫：「音樂與音訊」權限的狀態（android-flows §4.2）。0＝有、1＝可以向系統要、
     * 2＝系統不再問（拒絕過兩次；要到 App 資訊頁開）。
     */
    public int audioPermission() {
        String perm = audioPerm();
        if (checkSelfPermission(perm) == android.content.pm.PackageManager.PERMISSION_GRANTED) {
            // 允許了（包括在系統設定裡）：舊的「系統不再問」記號清掉
            getSharedPreferences("karastella_perm", MODE_PRIVATE).edit().putBoolean("denied_audio", false).apply();
            return 0;
        }
        if (audioAsking || shouldShowRequestPermissionRationale(perm)) {
            return 1;
        }
        // 「系統不再問」只照權限框回來時的判斷記（onRequestPermissionsResult）：點框外面關掉、在系統設定收回都不算
        boolean denied = getSharedPreferences("karastella_perm", MODE_PRIVATE).getBoolean("denied_audio", false);
        return denied ? 2 : 1;
    }

    /** Rust 端呼叫：向系統要「音樂與音訊」權限（跳系統的權限框；結果由 Rust 端輪詢 audioPermission）。 */
    public void requestAudio() {
        if (audioAsking) {
            // 權限框還開著：不再要一次（第二次會立刻收到空的結果，說明卡會閃成「到 App 資訊頁開啟」）
            return;
        }
        audioAsking = true;
        // 要之前系統要不要顯示說明：之前要、回來後不要、而且拒絕＝這次是「不再詢問」（第一次點框外面關掉不算）
        audioRationaleBefore = shouldShowRequestPermissionRationale(audioPerm());
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                try {
                    requestPermissions(new String[] {audioPerm()}, 0x4b56);
                } catch (RuntimeException e) {
                    audioAsking = false;
                    Log.w("Karastella", "requestAudio: " + e);
                }
            }
        });
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode == 0x4b56) {
            audioAsking = false;
            if (grantResults.length == 0) {
                return;
            }
            // 拒絕了而且系統不再顯示說明（＝拒絕過兩次）才記成「系統不再問」；允許了就清掉
            boolean granted = grantResults[0] == android.content.pm.PackageManager.PERMISSION_GRANTED;
            boolean never = !granted && audioRationaleBefore && !shouldShowRequestPermissionRationale(audioPerm());
            getSharedPreferences("karastella_perm", MODE_PRIVATE).edit().putBoolean("denied_audio", never).apply();
        }
    }

    /** Rust 端呼叫：打開這個 App 的「應用程式資訊」頁（系統不再問權限時從這裡開）。 */
    public void openAppInfo() {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                try {
                    startActivity(new Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                            Uri.parse("package:" + getPackageName())));
                } catch (RuntimeException e) {
                    Log.w("Karastella", "openAppInfo: " + e);
                }
            }
        });
    }

    private static final java.util.concurrent.atomic.AtomicInteger volumeChanges =
            new java.util.concurrent.atomic.AtomicInteger();
    private static boolean volumesWatched = false;

    /**
     * Rust 端呼叫：這次開 App 以來，記憶卡、隨身碟掛上或拔掉過幾次。拿到別台裝置改過的記憶卡，資料夾的時刻不一定會變，
     * 所以次數不同時就不沿用記得的內容。看不了時回 -1（一律重讀）。
     */
    public int volumeChanges() {
        synchronized (volumeChanges) {
            if (!volumesWatched) {
                try {
                    getApplicationContext().getSystemService(android.os.storage.StorageManager.class)
                            .registerStorageVolumeCallback(Runnable::run,
                                    new android.os.storage.StorageManager.StorageVolumeCallback() {
                                        @Override
                                        public void onStateChanged(android.os.storage.StorageVolume v) {
                                            volumeChanges.incrementAndGet();
                                        }
                                    });
                    volumesWatched = true;
                } catch (RuntimeException | LinkageError e) {
                    return -1;
                }
            }
        }
        return volumeChanges.get();
    }

    /**
     * Rust 端呼叫：媒體庫現在是第幾版（一有歌曲新增、刪除、改標籤就會變），用來判斷記得的清單能不能沿用。
     * 系統只保證新增與修改時版本會往前，所以連總數一起比（刪除時總數會少）。
     * Android 11 以前問不到細的版本，回 null（每次重查）。
     */
    public String libraryVersion() {
        if (android.os.Build.VERSION.SDK_INT < 30) {
            return null;
        }
        try (android.database.Cursor c = getContentResolver().query(
                android.provider.MediaStore.Audio.Media.EXTERNAL_CONTENT_URI,
                new String[] {android.provider.MediaStore.Audio.Media._ID}, null, null, null)) {
            return android.provider.MediaStore.getVersion(this) + ":"
                    + android.provider.MediaStore.getGeneration(this, android.provider.MediaStore.VOLUME_EXTERNAL)
                    + ":" + (c == null ? -1 : c.getCount());
        } catch (RuntimeException e) {
            return null;
        }
    }

    /**
     * Rust 端呼叫：Android 媒體庫（MediaStore）裡的音樂（design/player §5.3 C2）。JSON 陣列，每首 path、title、artist、
     * album_artist、album、genre、year、added、duration、track。沒有「音樂與音訊」的讀取權限時回 null（不跳權限框：
     * Rust 端先出授權說明卡，android-flows §4.2）；查不了也回 null。
     */
    public String queryLibrary() {
        if (checkSelfPermission(audioPerm()) != android.content.pm.PackageManager.PERMISSION_GRANTED) {
            return null;
        }
        String[] cols = {
            android.provider.MediaStore.Audio.Media.DATA,
            android.provider.MediaStore.Audio.Media.TITLE,
            android.provider.MediaStore.Audio.Media.ARTIST,
            "album_artist",
            android.provider.MediaStore.Audio.Media.ALBUM,
            android.provider.MediaStore.Audio.Media.YEAR,
            android.provider.MediaStore.Audio.Media.DATE_ADDED,
            android.provider.MediaStore.Audio.Media.DURATION,
            android.provider.MediaStore.Audio.Media.TRACK,
            android.os.Build.VERSION.SDK_INT >= 30 ? "genre" : android.provider.MediaStore.Audio.Media.TITLE,
        };
        org.json.JSONArray out = new org.json.JSONArray();
        try (android.database.Cursor c = getContentResolver().query(
                android.provider.MediaStore.Audio.Media.EXTERNAL_CONTENT_URI, cols,
                android.provider.MediaStore.Audio.Media.IS_MUSIC + " != 0", null, null)) {
            if (c == null) {
                return null;
            }
            boolean genre = android.os.Build.VERSION.SDK_INT >= 30;
            while (c.moveToNext()) {
                String path = c.getString(0);
                if (path == null || path.isEmpty()) {
                    continue;
                }
                org.json.JSONObject j = new org.json.JSONObject();
                j.put("path", path);
                j.put("title", nz(c.getString(1)));
                j.put("artist", unknown(c.getString(2)));
                j.put("album_artist", nz(c.getString(3)));
                j.put("album", nz(c.getString(4)));
                j.put("year", c.getInt(5));
                j.put("added", c.getLong(6));
                j.put("duration", c.getLong(7));
                j.put("track", c.getInt(8));
                j.put("genre", genre ? nz(c.getString(9)) : "");
                out.put(j);
            }
        } catch (RuntimeException | org.json.JSONException e) {
            Log.w("Karastella", "媒體庫查不了：" + e);
            return null;
        }
        return out.toString();
    }

    private static String nz(String s) {
        return s == null ? "" : s;
    }

    /** 媒體庫把沒有演出者的寫成 "<unknown>"：當成空的（畫面上顯示「（未知）」）。 */
    private static String unknown(String s) {
        return s == null || "<unknown>".equals(s) ? "" : s;
    }

    /** Rust 端呼叫：系統的高對比開著嗎。 */
    public boolean highContrast() {
        return highContrast(this);
    }

    /** 系統的高對比：Android 14 起看「對比」有沒有調到最高；各版本都看「高對比文字」。 */
    static boolean highContrast(android.content.Context c) {
        if (android.os.Build.VERSION.SDK_INT >= 34) {
            android.app.UiModeManager m = c.getSystemService(android.app.UiModeManager.class);
            if (m != null && m.getContrast() >= 0.99f) {
                return true;
            }
        }
        try {
            return android.provider.Settings.Secure.getInt(c.getContentResolver(),
                    "high_text_contrast_enabled", 0) == 1;
        } catch (Exception e) {
            return false;
        }
    }

    /**
     * Rust 端呼叫：系統把動畫關掉了沒（無障礙的「移除動畫」會把動畫時長比例設成 0；開發人員選項也可以設）。
     * 讀取中的圖案這時畫靜止的一格（藍圖）。讀不到時當作沒關。
     */
    public boolean animationsOff() {
        try {
            return android.provider.Settings.Global.getFloat(getContentResolver(),
                    android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f;
        } catch (Exception e) {
            return false;
        }
    }

    /**
     * Rust 端呼叫：播放（掃光）中請系統把這個視窗維持在螢幕支援的最高更新率；暫停就交還給系統決定（PV-429）。
     * HyperOS 的智慧更新率會把變動少的畫面降到 50 Hz，逐字掃光一格 20 ms 看得出頓。
     * 只挑和目前解析度相同的模式，不換解析度。
     */
    public void highRefresh(final boolean on) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                WindowManager.LayoutParams lp = getWindow().getAttributes();
                int mode = 0;
                float rate = 0f;
                if (on) {
                    Display d = getWindow().getDecorView().getDisplay();
                    if (d == null) {
                        d = getWindowManager().getDefaultDisplay();
                    }
                    Display.Mode cur = d.getMode();
                    for (Display.Mode m : d.getSupportedModes()) {
                        if (m.getPhysicalWidth() == cur.getPhysicalWidth()
                                && m.getPhysicalHeight() == cur.getPhysicalHeight()
                                && m.getRefreshRate() > rate) {
                            rate = m.getRefreshRate();
                            mode = m.getModeId();
                        }
                    }
                }
                wantRate = rate;
                applyFrameRate();
                if (lp.preferredDisplayModeId == mode && lp.preferredRefreshRate == rate) {
                    return;
                }
                lp.preferredDisplayModeId = mode;
                lp.preferredRefreshRate = rate;
                getWindow().setAttributes(lp);
                Log.i("Karastella", "更新率：" + (on ? ("播放中，要求 " + rate + " Hz") : "交還給系統"));
            }
        });
    }

    /** Rust 端呼叫：播放狀態交給通知區與鎖定畫面的播放控制（design/player §5.2；JSON，見 PlaybackService.update）。 */
    public void mediaUpdate(String json) {
        // Rust 從自己的執行緒（沒有 Looper）呼叫；媒體工作階段與音訊焦點的回呼要 Handler，交給 UI 執行緒
        // （直接在 Rust 的執行緒建時丟「Can't create handler…」，之後每次都在 requestFocus 撞空的 AudioManager；
        // 系統記錄）
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                PlaybackService.update(KarastellaActivity.this, json);
            }
        });
    }

    /** Rust 端呼叫：這首的封面（原始圖檔；空的＝沒有封面，用 App 圖示）。 */
    public void mediaArt(byte[] data) {
        PlaybackService.art(this, data);
    }

    /** Rust 端呼叫：通知區、耳機按鍵的指令與音訊焦點、裝置變化的事件（一次一筆；沒有時 null）。 */
    public String takeMediaEvent() {
        return PlaybackService.take();
    }

    /**
     * Rust 端呼叫：別的 App 正在播的（JSON：title、artist、album、duration；design/player §5.13）。正在播的優先，
     * 都暫停時取最近的一個；正在播的沒有曲名（廣告、直播）時不改取暫停著的。沒有「通知存取」、沒有別的 App 在播時回 null。
     */
    public String nowPlaying() {
        try {
            android.media.session.MediaSessionManager msm =
                    getSystemService(android.media.session.MediaSessionManager.class);
            android.media.MediaMetadata found = null;
            // 正在播、但不知道是哪一首（廣告、直播）：暫停著的那一首不是你現在在聽的
            boolean unnamed = false;
            for (android.media.session.MediaController c : msm.getActiveSessions(
                    new android.content.ComponentName(this, MediaListener.class))) {
                if (getPackageName().equals(c.getPackageName())) {
                    continue;
                }
                android.media.session.PlaybackState s = c.getPlaybackState();
                boolean playing = s != null && s.getState() == android.media.session.PlaybackState.STATE_PLAYING;
                android.media.MediaMetadata m = c.getMetadata();
                String title = m == null ? null : m.getString(android.media.MediaMetadata.METADATA_KEY_TITLE);
                if (title == null || title.trim().isEmpty()) {
                    unnamed |= playing;
                    continue;
                }
                if (playing) {
                    found = m;
                    unnamed = false;
                    break;
                }
                if (found == null) {
                    found = m;
                }
            }
            if (found == null || unnamed) {
                return null;
            }
            org.json.JSONObject o = new org.json.JSONObject();
            o.put("title", found.getString(android.media.MediaMetadata.METADATA_KEY_TITLE));
            o.put("artist", found.getString(android.media.MediaMetadata.METADATA_KEY_ARTIST));
            o.put("album", found.getString(android.media.MediaMetadata.METADATA_KEY_ALBUM));
            o.put("duration", Math.max(0, found.getLong(android.media.MediaMetadata.METADATA_KEY_DURATION)));
            return o.toString();
        } catch (Exception e) {
            Log.w("Karastella", "nowPlaying: " + e);
            return null;
        }
    }

    /** Rust 端呼叫：系統的三個顏色（樣式包的 system:*；和浮動歌詞同一個算法）。 */
    public String systemColors() {
        return OverlayService.systemColors(this);
    }

    /**
     * Rust 端每隔一下呼叫：浮動歌詞通知列「改選歌詞」交來的這首（JSON），沒有回 null（取一次就清掉）。
     * App 原本沒開、由通知列開起來時，第一次呼叫看啟動的 Intent。
     */
    public String takeChoose() {
        synchronized (lock) {
            if (!chooseStartChecked) {
                chooseStartChecked = true;
                Intent i = getIntent();
                if (i != null && chooseReady == null) {
                    chooseReady = i.getStringExtra(EXTRA_CHOOSE);
                    i.removeExtra(EXTRA_CHOOSE);
                }
            }
            String r = chooseReady;
            chooseReady = null;
            return r;
        }
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        String choose = intent.getStringExtra(EXTRA_CHOOSE);
        if (choose != null) {
            synchronized (lock) {
                chooseReady = choose;
                chooseStartChecked = true;
            }
            intent.removeExtra(EXTRA_CHOOSE);
        }
        setIntent(intent);
        ArrayList<Uri> out = new ArrayList<Uri>();
        collect(intent, out);
        if (!out.isEmpty()) {
            synchronized (lock) {
                ready = out.toArray(new Uri[0]);
            }
        }
    }

    /**
     * Rust 端呼叫（Slint 的後端起來之後）：要不要讓 Slint 的文字輸入 View 拿焦點。
     * Slint 在畫面上放了一個全螢幕、可以拿焦點的文字編輯 View；接了實體鍵盤時系統離開觸控模式、把焦點交給它，
     * 輸入法就會先接走字母鍵的按下（R0 的 S5：F、J 只收到放開）。打點靠按下的時刻，不打字的畫面就關掉它。
     */
    public void setTextInput(final boolean on) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                View root = findViewById(android.R.id.content);
                int n = setTextInputIn(root, on);
                InputMethodManager imm = (InputMethodManager) getSystemService(INPUT_METHOD_SERVICE);
                if (!on) {
                    if (imm != null && root != null) {
                        imm.hideSoftInputFromWindow(root.getWindowToken(), 0);
                    }
                    // 游標把手（Slint 另外開的小浮動視窗）也收掉：文字框連同對話框一起關掉時 Slint 不會送「停用輸入法」，
                    // 把手就一直留在畫面上（例：尋找對話框關掉後留一個把手）
                    hideSlintHandles(findSlintInputView(root));
                } else {
                    // 文字框剛拿到焦點：Slint 那時叫的螢幕鍵盤因為 View 還不能拿焦點而沒出來，這裡補叫一次
                    // （任何文字框都會叫不出螢幕鍵盤）
                    View input = findSlintInputView(root);
                    if (input != null && imm != null) {
                        input.requestFocus();
                        imm.showSoftInput(input, 0);
                    }
                }
                Log.i("Karastella", "文字輸入 View：" + (on ? "可以" : "不能") + "拿焦點（" + n + " 個）");
            }
        });
    }

    /**
     * 收掉 Slint 文字輸入 View 的游標與選取把手：它的 setCursorPos(0,0,0,0,0,0)＝把手數 0（Slint 收鍵盤時也這樣叫）。
     * 那個類別不是 public，用反射叫；找不到方法（Slint 改版）時只記一行、不影響其他。
     */
    private static void hideSlintHandles(View input) {
        if (input == null) {
            return;
        }
        try {
            java.lang.reflect.Method m = input.getClass().getMethod("setCursorPos",
                    int.class, int.class, int.class, int.class, int.class, int.class);
            m.setAccessible(true);
            m.invoke(input, 0, 0, 0, 0, 0, 0);
        } catch (Exception e) {
            Log.w("Karastella", "收不掉游標把手：" + e);
        }
    }

    /** Slint 放的文字輸入 View（沒有時 null）。 */
    private static View findSlintInputView(View v) {
        if (v == null) {
            return null;
        }
        if (v.onCheckIsTextEditor() && v.getClass().getName().endsWith("SlintInputView")) {
            return v;
        }
        if (v instanceof ViewGroup) {
            ViewGroup g = (ViewGroup) v;
            for (int k = 0; k < g.getChildCount(); k++) {
                View found = findSlintInputView(g.getChildAt(k));
                if (found != null) {
                    return found;
                }
            }
        }
        return null;
    }

    private static int setTextInputIn(View v, boolean on) {
        if (v == null) {
            return 0;
        }
        int n = 0;
        if (v.onCheckIsTextEditor() && v.getClass().getName().endsWith("SlintInputView")) {
            v.setFocusable(on);
            v.setFocusableInTouchMode(on);
            if (!on) {
                v.clearFocus();
            }
            n++;
        }
        if (v instanceof ViewGroup) {
            ViewGroup g = (ViewGroup) v;
            for (int k = 0; k < g.getChildCount(); k++) {
                n += setTextInputIn(g.getChildAt(k), on);
            }
        }
        return n;
    }

    /**
     * Rust 端呼叫：把一段文字（打好的歌詞）交給系統的分享選單（暫定，PV-151）。
     * 打包工具不能宣告 ContentProvider，所以分享的是文字內容、不是檔案；檔名放在標題。
     */
    public void shareText(final String title, final String text) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                Intent i = new Intent(Intent.ACTION_SEND);
                i.setType("text/plain");
                i.putExtra(Intent.EXTRA_TEXT, text);
                i.putExtra(Intent.EXTRA_SUBJECT, title);
                i.putExtra(Intent.EXTRA_TITLE, title);
                try {
                    startActivity(Intent.createChooser(i, title));
                } catch (RuntimeException e) {
                    Log.w("Karastella", "分享選單開不了：" + e);
                }
            }
        });
    }

    /**
     * Rust 端呼叫：把幾個檔（路徑一行一個；記錄檔）交給系統的分享畫面。收的 App 只拿得到這幾個檔、只能讀。
     * 回傳有沒有檔可以分享。
     */
    public boolean shareFiles(final String title, String paths) {
        final ArrayList<Uri> uris = new ArrayList<>();
        ArrayList<File> files = new ArrayList<>();
        for (String p : paths.split("\n")) {
            File f = new File(p);
            if (f.isFile()) {
                files.add(f);
                uris.add(ShareProvider.uriOf(this, f));
            }
        }
        if (uris.isEmpty()) {
            return false;
        }
        ShareProvider.offer(files.toArray(new File[0]));
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                Intent i = new Intent(uris.size() == 1 ? Intent.ACTION_SEND : Intent.ACTION_SEND_MULTIPLE);
                i.setType("text/plain");
                if (uris.size() == 1) {
                    i.putExtra(Intent.EXTRA_STREAM, uris.get(0));
                } else {
                    i.putParcelableArrayListExtra(Intent.EXTRA_STREAM, uris);
                }
                i.putExtra(Intent.EXTRA_SUBJECT, title);
                // 讀取權限照 ClipData 給：每一個檔都要列進去
                android.content.ClipData clip = android.content.ClipData.newRawUri(title, uris.get(0));
                for (int k = 1; k < uris.size(); k++) {
                    clip.addItem(new android.content.ClipData.Item(uris.get(k)));
                }
                i.setClipData(clip);
                i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                try {
                    startActivity(Intent.createChooser(i, title));
                } catch (RuntimeException e) {
                    Log.w("Karastella", "分享畫面開不了：" + e);
                }
            }
        });
        return true;
    }

    /**
     * Rust 端呼叫：目前播歌大概走哪一種輸出（延遲校正照它分開記；暫定 PV-155）。
     * Android 不直接說媒體走哪一個裝置，照系統的優先順序猜：藍牙（A2DP、LE Audio）→ USB → 有線耳機 → 內建喇叭。
     * 回傳像 `android:bluetooth:藍牙喇叭名稱`、`android:speaker` 的字串。
     */
    public String outputRoute() {
        AudioManager am = (AudioManager) getSystemService(AUDIO_SERVICE);
        if (am == null) {
            return "android:unknown";
        }
        AudioDeviceInfo[] devs = am.getDevices(AudioManager.GET_DEVICES_OUTPUTS);
        String[] kinds = {"bluetooth", "usb", "wired", "speaker"};
        for (String kind : kinds) {
            for (AudioDeviceInfo d : devs) {
                if (kind.equals(kindOf(d.getType()))) {
                    CharSequence n = d.getProductName();
                    String name = n == null ? "" : n.toString().trim();
                    // 內建喇叭的產品名稱是機型名稱，不必放
                    return kind.equals("speaker") || name.isEmpty() ? "android:" + kind : "android:" + kind + ":" + name;
                }
            }
        }
        return "android:unknown";
    }

    private static String kindOf(int type) {
        switch (type) {
            case AudioDeviceInfo.TYPE_BLUETOOTH_A2DP:
            case AudioDeviceInfo.TYPE_BLE_HEADSET:
            case AudioDeviceInfo.TYPE_BLE_SPEAKER:
            case AudioDeviceInfo.TYPE_BLE_BROADCAST:
                return "bluetooth";
            case AudioDeviceInfo.TYPE_USB_HEADSET:
            case AudioDeviceInfo.TYPE_USB_DEVICE:
            case AudioDeviceInfo.TYPE_USB_ACCESSORY:
                return "usb";
            case AudioDeviceInfo.TYPE_WIRED_HEADSET:
            case AudioDeviceInfo.TYPE_WIRED_HEADPHONES:
            case AudioDeviceInfo.TYPE_LINE_ANALOG:
                return "wired";
            case AudioDeviceInfo.TYPE_BUILTIN_SPEAKER:
                return "speaker";
            default:
                return "";
        }
    }

    /** Rust 端每隔一下呼叫：有新的網址就交出去（取消＝空陣列），沒有回 null。 */
    public Uri[] takeFiles() {
        synchronized (lock) {
            Uri[] r = ready;
            ready = null;
            return r;
        }
    }

    /** 意圖裡的網址：ClipData（選檔畫面選好幾個、分享）→ EXTRA_STREAM → getData。 */
    private static void collect(Intent intent, ArrayList<Uri> out) {
        ClipData clip = intent.getClipData();
        if (clip != null) {
            for (int k = 0; k < clip.getItemCount(); k++) {
                Uri u = clip.getItemAt(k).getUri();
                if (u != null) {
                    out.add(u);
                }
            }
        }
        // EXTRA_STREAM：SEND_MULTIPLE 是清單、SEND 是一個（照動作取，取錯型別系統會記一行轉型警告）
        if (out.isEmpty() && Intent.ACTION_SEND_MULTIPLE.equals(intent.getAction())) {
            ArrayList<Parcelable> list = intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM);
            if (list != null) {
                for (Parcelable p : list) {
                    if (p instanceof Uri) {
                        out.add((Uri) p);
                    }
                }
            }
        }
        if (out.isEmpty() && Intent.ACTION_SEND.equals(intent.getAction())) {
            Parcelable p = intent.getParcelableExtra(Intent.EXTRA_STREAM);
            if (p instanceof Uri) {
                out.add((Uri) p);
            }
        }
        if (out.isEmpty() && intent.getData() != null) {
            out.add(intent.getData());
        }
    }
}
