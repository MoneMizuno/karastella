package io.github.karastella;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;

import java.io.File;
import java.io.FileNotFoundException;
import java.util.HashMap;
import java.util.Map;

/**
 * 分享記錄檔用：只給「剛剛按了分享的那幾個檔」，只能讀。不對外公開（manifest 的 exported=false），收的 App 靠分享時
 * 給的一次性讀取權限打開；網址裡只有檔名，不收路徑，拿不到別的檔。
 */
public class ShareProvider extends ContentProvider {
    /** 這次可以分享的檔（檔名 → 檔）。行程結束就沒有了。 */
    private static final Map<String, File> FILES = new HashMap<>();

    /** 換成這幾個檔（上次分享的不再給）。 */
    static void offer(File[] files) {
        synchronized (FILES) {
            FILES.clear();
            for (File f : files) {
                FILES.put(f.getName(), f);
            }
        }
    }

    static Uri uriOf(Context c, File f) {
        return Uri.parse("content://" + c.getPackageName() + ".share/" + Uri.encode(f.getName()));
    }

    private static File find(Uri uri) {
        synchronized (FILES) {
            return FILES.get(uri.getLastPathSegment());
        }
    }

    @Override
    public boolean onCreate() {
        return true;
    }

    @Override
    public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        File f = find(uri);
        if (f == null || !"r".equals(mode)) {
            throw new FileNotFoundException(String.valueOf(uri));
        }
        return ParcelFileDescriptor.open(f, ParcelFileDescriptor.MODE_READ_ONLY);
    }

    @Override
    public String getType(Uri uri) {
        return "text/plain";
    }

    /** 收的 App 問檔名與大小。 */
    @Override
    public Cursor query(Uri uri, String[] want, String where, String[] args, String order) {
        String[] cols = want != null ? want
                : new String[] {OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE};
        MatrixCursor c = new MatrixCursor(cols, 1);
        File f = find(uri);
        if (f != null) {
            Object[] row = new Object[cols.length];
            for (int i = 0; i < cols.length; i++) {
                row[i] = OpenableColumns.DISPLAY_NAME.equals(cols[i]) ? f.getName()
                        : OpenableColumns.SIZE.equals(cols[i]) ? (Object) f.length() : null;
            }
            c.addRow(row);
        }
        return c;
    }

    @Override
    public Uri insert(Uri uri, ContentValues v) {
        throw new UnsupportedOperationException();
    }

    @Override
    public int delete(Uri uri, String where, String[] args) {
        throw new UnsupportedOperationException();
    }

    @Override
    public int update(Uri uri, ContentValues v, String where, String[] args) {
        throw new UnsupportedOperationException();
    }
}
