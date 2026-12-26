package io.github.karastella;

import android.content.ComponentName;
import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.drawable.Icon;
import android.service.quicksettings.Tile;
import android.service.quicksettings.TileService;

/**
 * 快速設定的一格「Karastella 常亮」（design/player §5.7 A-2）：和浮動歌詞通知的「螢幕常亮」同一個開關，只影響這一次。
 * 跑在浮動歌詞的行程（manifest 的 android:process=":overlay"），直接問 OverlayService；浮動歌詞沒開時這一格不能按。
 * 圖示用畫的（太陽：圓＋8 道光），不靠字型或系統的圖示資源。
 */
public class KeepAwakeTile extends TileService {
    /** 請系統重新問這一格的狀態（開關變了、浮動歌詞開了或關了）。 */
    static void refresh(Context c) {
        try {
            TileService.requestListeningState(c, new ComponentName(c, KeepAwakeTile.class));
        } catch (RuntimeException e) {
            // 使用者沒把這一格加進快速設定時，系統可能拒絕：不影響浮動歌詞
        }
    }

    @Override
    public void onStartListening() {
        update();
    }

    @Override
    public void onClick() {
        OverlayService s = OverlayService.running;
        if (s != null) {
            s.toggleKeep();
        }
        update();
    }

    private void update() {
        Tile t = getQsTile();
        if (t == null) {
            return;
        }
        OverlayService s = OverlayService.running;
        t.setLabel(OverlayService.nativeTr("{app} 常亮"));
        t.setIcon(Icon.createWithBitmap(sun()));
        if (s == null) {
            t.setState(Tile.STATE_UNAVAILABLE);
            t.setSubtitle(OverlayService.nativeTr("浮動歌詞未開啟"));
        } else {
            boolean on = OverlayService.nativeKeepSwitch();
            t.setState(on ? Tile.STATE_ACTIVE : Tile.STATE_INACTIVE);
            t.setSubtitle(OverlayService.nativeTr(on ? "開" : "關"));
        }
        t.updateTile();
    }

    /** 太陽的圖示（白色、透明底；系統照狀態上色）。 */
    private Bitmap sun() {
        int n = Math.round(24 * getResources().getDisplayMetrics().density);
        Bitmap b = Bitmap.createBitmap(n, n, Bitmap.Config.ARGB_8888);
        Canvas c = new Canvas(b);
        Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
        p.setColor(0xffffffff);
        float m = n / 2f;
        c.drawCircle(m, m, n * 0.2f, p);
        p.setStrokeWidth(n * 0.09f);
        p.setStrokeCap(Paint.Cap.ROUND);
        for (int i = 0; i < 8; i++) {
            double a = i * Math.PI / 4;
            float cx = (float) Math.cos(a);
            float cy = (float) Math.sin(a);
            c.drawLine(m + cx * n * 0.32f, m + cy * n * 0.32f, m + cx * n * 0.44f, m + cy * n * 0.44f, p);
        }
        return b;
    }
}
