"""時間軸（studio-ui §1.3、§1.7、§1.8、§1.9、§3.2 S8～S11、S24；editor-design §2）。

- 單一自繪的 QWidget（tech-stack §3），只畫看得到的部分：
  - 波形是 Rust 畫好的影像磚（每塊 512 像素寬，照縮放快取）；畫面只貼上去，不逐取樣運算。
  - 單位方塊每次照核心給的「看得到的方塊」畫（`Session.timeline_spans`；有效時間、推算與上限、重疊時的子列都是核心算的）。
- 顏色一律取 QPalette 的角色（studio-ui §1.8）：方塊 `Button`、選到的 `Highlight`、播放頭 `WindowText` 細線加頂端三角、
  A-B 循環區 `Highlight` 半透明、沒有自己的開始（借行頭或推算來的）的方塊用 `Mid` 虛線框。
- 指令面（studio-ui §4.1）：和歌詞表共用同一組指令（方向鍵、微調、播放鍵）；輸入法關閉。
- 拖曳方塊的左緣改那個單位的開始，最後一個單位明寫的結束可以拖右緣（行尾）；放開時才改（一個復原步驟），Esc 取消。
- 拖曳出選取範圍（S10；studio-ui §1.9）：在一列的空白處或方塊中間拖，選到那一列（那條軌）在這段時間裡碰到的單位
  （PV-36）；從時間尺或波形開始拖時是主軌（點一下仍然是跳到那裡，放開時才跳）。打點模式中不拉範圍。範圍裡的方塊用
  半透明的選取色標出；在範圍上按右鍵開 S10。
- 跟隨播放頭（studio-ergonomics §1）：翻頁（走到右邊 85% 時翻頁，預設）／置中／不跟隨；手動捲動後暫停跟隨，
  按播放或 3 秒沒捲動後回復。播放中在閒置空檔先畫下一塊磚（每次只畫一塊）。
- 人體工學（studio-ergonomics §1、§4）：Ctrl＋滾輪照滾動量縮放（一格 ×1.25，以游標為中心；觸控板捏合同），
  Shift＋滾輪左右捲，不加修飾鍵的滾輪照選項（上下捲〔預設〕／左右捲／縮放）；觸控板左右滑＝左右捲；按住中鍵拖曳捲動。
  縮放範圍：1 秒佔滿整個寬～整首；碰到時狀態列提示一次。縮放時游標旁浮出顯示範圍，0.8 秒後淡出。
  右上角常駐縮放列（[−] 刻度 [+]、整首、選取、跟隨 ▾、顯示範圍可直接打秒數）。
  鍵盤（時間軸有焦點）：Ctrl+←／→ 捲一成寬、Ctrl+PgUp／PgDn 捲一整頁、Home／End 到開頭／結尾（←／→ 照舊是單位移動）。
"""

import math
import re
import time

import karastella
from karastella_qt.appearance import line_color
from karastella_qt.i18n import translate
from karastella_qt.texts import time_text
from PySide6.QtCore import QCoreApplication, QEasingCurve, QEvent, QPoint, QPointF, QPropertyAnimation, QRectF, QSize, Qt, QTimer, Signal
from PySide6.QtGui import QColor, QContextMenuEvent, QIcon, QImage, QMouseEvent, QPainter, QPalette, QPen, QPixmap, QPolygonF
from PySide6.QtWidgets import (
    QDockWidget,
    QFrame,
    QGraphicsOpacityEffect,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QMenu,
    QScrollBar,
    QSlider,
    QToolButton,
    QVBoxLayout,
    QWidget,
)

from karastella_studio import source_mode
from karastella_studio.lyrics_table import track_name
from karastella_studio.multisel import merged_range

TILE = 512
# 縮放的範圍（每像素幾毫秒）：最細＝1 秒佔滿整個寬、最粗＝整首（studio-ergonomics §1；mpp_range）；這兩個只是保底
MIN_MPP, MAX_MPP = 0.01, 100_000.0
FINEST_MS = 1000.0
# 一格（滾輪 120、鍵盤一下、縮放列一下）縮放多少（studio-ergonomics §0 第 4 點）
ZOOM_STEP = 1.25
# 波形的高度最多放大幾倍（Alt＋滾輪，一格也是 ZOOM_STEP）
WAVE_GAIN_MAX = 16.0
# 鍵盤捲動：Ctrl+←／→ 一次捲多少寬
SCROLL_FRACTION = 0.10
# 手動捲動後暫停跟隨播放頭幾秒（studio-ergonomics §1）
FOLLOW_IDLE_S = 3.0
# 跟隨播放頭的方式與不加修飾鍵的滾輪（設定 [editor] timeline_follow、timeline_wheel）
FOLLOW_MODES = ("page", "center", "off")
WHEEL_MODES = ("vertical", "horizontal", "zoom")
# 縮放時浮出的顯示範圍：停多久、淡出多久（毫秒）
TOAST_MS, TOAST_FADE_MS = 800, 200
# 縮放列的刻度格數（對數刻度）
SLIDER_STEPS = 1000
# 跟隨播放頭：走到這個比例就翻頁，翻到這個比例
FOLLOW_AT, FOLLOW_TO = 0.85, 0.10
# 拖曳的把手（距離方塊邊緣幾像素內）
# 吸附到波形零交越的範圍（前後各幾毫秒；PV-66）
SNAP_MS = 10.0
EDGE_PX = 4
# 拖了幾像素才算拖曳（以下當作點一下）
DRAG_PX = 3
# 拖曳時試聽：至少隔多久才換一段（秒）
AUDITION_EVERY_S = 0.08
# 磚的快取上限（塊）
TILE_CACHE = 96
# 時間尺刻度的候選（毫秒）
STEPS = (1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000, 10_000, 15_000, 30_000, 60_000, 120_000, 300_000, 600_000)


def blend(a, b, t):
    return QColor.fromRgbF(a.redF() + (b.redF() - a.redF()) * t, a.greenF() + (b.greenF() - a.greenF()) * t, a.blueF() + (b.blueF() - a.blueF()) * t)


class TimelineView(QWidget):
    # 點到的站：(軌 id, 行 id, 站)
    stationClicked = Signal(int, int, object)
    # 拖曳放開：(軌 id, 行 id, 站, 新的有效時間)
    stationDragged = Signal(int, int, object, int)
    # 拖曳中到了哪裡（毫秒）：停著時試聽
    dragMoved = Signal(float)
    # 點時間尺或波形：跳到那裡
    seekRequested = Signal(float)
    # 拖曳出的選取範圍：(軌 id 或 0＝主軌, 開始, 結束)
    bandSelected = Signal(int, float, float)
    # Ctrl＋拖曳：加一段（不連續的多段選取）
    bandAdded = Signal(int, float, float)

    def __init__(self, timeline):
        super().__init__()
        self.tl = timeline
        self.setObjectName("timeline.view")
        self.setFocusPolicy(Qt.FocusPolicy.StrongFocus)
        self.setAttribute(Qt.WidgetAttribute.WA_OpaquePaintEvent)
        # 指令面：輸入法關閉（studio-ui §1.8）
        self.setAttribute(Qt.WidgetAttribute.WA_InputMethodEnabled, False)
        self.setMouseTracking(True)
        self._drag = None
        self._press = None
        # 拉選取範圍：{"track", "x", "x1", "moved", "seek"}（seek：從時間尺或波形開始，沒拖就跳過去）
        self._band = None
        # 版面的尺寸（字型、語言改了才重算；x_of 每個方塊都要用，打點中才不會卡）
        self._metrics = None
        # 按住中鍵拖曳捲動：{"x", "t0"}
        self._pan = None

    def changeEvent(self, e):
        if e.type() in (QEvent.Type.FontChange, QEvent.Type.LanguageChange, QEvent.Type.StyleChange):
            self._metrics = None
        super().changeEvent(e)

    def event(self, e):
        # 觸控板捏合：macOS、Linux 送原生手勢（Windows 的捏合是 Ctrl＋滾輪，在 wheelEvent）
        if e.type() == QEvent.Type.NativeGesture and e.gestureType() == Qt.NativeGestureType.ZoomNativeGesture:
            self.tl.zoom(1.0 + e.value(), self.t_of(e.position().x()), toast_x=e.position().x())
            e.accept()
            return True
        return super().event(e)

    def inputMethodQuery(self, query):
        if query == Qt.InputMethodQuery.ImEnabled:
            return False
        return super().inputMethodQuery(query)

    def minimumSizeHint(self):
        # 時間尺、波形與一條軌道一定看得到（停靠區不會把它擠到 0）
        m = self.metrics()
        return QSize(m["label"] + 200, m["ruler"] + m["wave"] + m["lane"])

    def sizeHint(self):
        m = self.metrics()
        return QSize(800, max(self.content_height(), m["ruler"] + m["wave"] + m["lane"] * 3) + 4)

    # ------------------------------------------------------------------ 版面

    def metrics(self):
        if self._metrics is not None:
            return self._metrics
        fm = self.fontMetrics()
        h = fm.height()
        self._metrics = {
            "label": max(fm.horizontalAdvance(translate("Timeline", "同時歌詞 9 9")), fm.horizontalAdvance("00:00.000")) + 16,
            "ruler": h + 8,
            "wave": max(48, h * 3),
            "lane": h + 10,
        }
        return self._metrics

    def lanes_top(self):
        m = self.metrics()
        return m["ruler"] + m["wave"]

    def lane_rects(self):
        """[(軌道, y, 高, 子列高)]。"""
        m = self.metrics()
        y = self.lanes_top() - self.tl.v_offset
        out = []
        for lane in self.tl.lanes:
            h = m["lane"] * lane[3]
            out.append((lane, y, h, m["lane"]))
            y += h
        return out

    def content_height(self):
        m = self.metrics()
        return self.lanes_top() + sum(m["lane"] * lane[3] for lane in self.tl.lanes)

    def x_of(self, t):
        return self.metrics()["label"] + (t - self.tl.t0) / self.tl.mpp

    def t_of(self, x):
        return self.tl.t0 + (x - self.metrics()["label"]) * self.tl.mpp

    def view_ms(self):
        return max(1.0, (self.width() - self.metrics()["label"]) * self.tl.mpp)

    # ------------------------------------------------------------------ 畫

    def paintEvent(self, e):
        tl = self.tl
        pal = self.palette()
        m = self.metrics()
        p = QPainter(self)
        p.fillRect(self.rect(), pal.color(QPalette.ColorRole.Base))
        w = self.width()
        left = m["label"]
        t_left, t_right = self.t_of(left), self.t_of(w)
        # 波形
        wave = QRectF(left, m["ruler"], w - left, m["wave"])
        if tl.has_wave():
            k0 = int(t_left // (TILE * tl.mpp))
            k1 = int(t_right // (TILE * tl.mpp)) + 1
            for k in range(max(0, k0), k1):
                pm = tl.tile(k, m["wave"])
                if pm is not None:
                    p.drawPixmap(QPointF(self.x_of(k * TILE * tl.mpp), m["ruler"]), pm)
        else:
            p.setPen(pal.color(QPalette.ColorRole.PlaceholderText))
            p.drawText(wave.adjusted(8, 0, -8, 0), Qt.AlignmentFlag.AlignVCenter | Qt.AlignmentFlag.AlignLeft, tl.empty_text())
        # A-B 循環區
        a, b = tl.loop()
        if a is not None and b is not None:
            hi = QColor(pal.color(QPalette.ColorRole.Highlight))
            hi.setAlphaF(0.25 if tl.loop_on() else 0.12)
            p.fillRect(QRectF(self.x_of(a), 0, (b - a) / tl.mpp, m["ruler"] + m["wave"]), hi)
        # 軌道
        p.save()
        p.setClipRect(QRectF(0, self.lanes_top(), w, self.height()))
        self._paint_lanes(p, pal, m, t_left, t_right)
        p.restore()
        # 時間尺（最後畫：蓋住捲到上面的軌道）
        self._paint_ruler(p, pal, m, t_left, t_right)
        # 左邊的軌名欄
        p.fillRect(QRectF(0, 0, left, self.height()), pal.color(QPalette.ColorRole.Window))
        p.setPen(pal.color(QPalette.ColorRole.WindowText))
        p.drawText(QRectF(4, m["ruler"], left - 8, m["wave"]), Qt.AlignmentFlag.AlignVCenter, translate("Timeline", "波形"))
        p.save()
        p.setClipRect(QRectF(0, self.lanes_top(), left, self.height()))
        for lane, y, h, _sub in self.lane_rects():
            name = translate("Timeline", "讀音") if lane[1] == "reading" else track_name(lane[2])
            p.drawText(QRectF(4, y, left - 8, h), Qt.AlignmentFlag.AlignVCenter, name)
            p.setPen(line_color(pal))
            p.drawLine(QPointF(0, y + h - 0.5), QPointF(w, y + h - 0.5))
            p.setPen(pal.color(QPalette.ColorRole.WindowText))
        p.restore()
        # 播放頭：細線＋頂端三角（studio-ui §1.8）
        ph = tl.playhead
        if ph is not None and t_left <= ph <= t_right:
            x = self.x_of(ph)
            c = pal.color(QPalette.ColorRole.WindowText)
            p.setPen(QPen(c, 1))
            p.drawLine(QPointF(x, 0), QPointF(x, self.height()))
            p.setBrush(c)
            p.setPen(Qt.PenStyle.NoPen)
            s = m["ruler"] / 2
            p.drawPolygon(QPolygonF([QPointF(x - s / 2, 0), QPointF(x + s / 2, 0), QPointF(x, s)]))
        # 拉選取範圍中
        b = self._band
        if b is not None and b["moved"]:
            band = QColor(pal.color(QPalette.ColorRole.Highlight))
            band.setAlphaF(0.25)
            x0, x1 = sorted((b["x"], b["x1"]))
            p.fillRect(QRectF(x0, self.lanes_top(), x1 - x0, self.height()), band)
        # 拖曳中的殘影
        if self._drag is not None and self._drag.get("moved"):
            x = self.x_of(self._drag["t"])
            p.setPen(QPen(pal.color(QPalette.ColorRole.Highlight), 2))
            p.drawLine(QPointF(x, self.lanes_top()), QPointF(x, self.height()))
            label = time_text(round(self._drag["t"]))
            fm = self.fontMetrics()
            r = QRectF(x + 4, self.lanes_top(), fm.horizontalAdvance(label) + 8, fm.height() + 4)
            p.fillRect(r, pal.color(QPalette.ColorRole.ToolTipBase))
            p.setPen(pal.color(QPalette.ColorRole.ToolTipText))
            p.drawText(r, Qt.AlignmentFlag.AlignCenter, label)
        p.end()

    def _paint_ruler(self, p, pal, m, t_left, t_right):
        w = self.width()
        p.fillRect(QRectF(0, 0, w, m["ruler"]), pal.color(QPalette.ColorRole.Window))
        fm = self.fontMetrics()
        need = fm.horizontalAdvance("00:00.000") + 24
        step = next((s for s in STEPS if s / self.tl.mpp >= need), STEPS[-1])
        p.setPen(pal.color(QPalette.ColorRole.WindowText))
        t = (max(0.0, t_left) // step) * step
        while t <= t_right:
            x = self.x_of(t)
            if x >= m["label"]:
                p.drawLine(QPointF(x, m["ruler"] - 6), QPointF(x, m["ruler"]))
                p.drawText(QPointF(x + 3, fm.ascent() + 2), time_text(int(t)))
            t += step
        p.setPen(line_color(pal))
        p.drawLine(QPointF(0, m["ruler"] - 0.5), QPointF(w, m["ruler"] - 0.5))

    def _paint_lanes(self, p, pal, m, t_left, t_right):
        tl = self.tl
        sel = tl.selection()
        in_range = tl.range_units()
        rects = {lane[0]: (y, sub) for lane, y, _h, sub in self.lane_rects()}
        button = pal.color(QPalette.ColorRole.Button)
        hi = pal.color(QPalette.ColorRole.Highlight)
        # 範圍：半透明的選取色（和歌詞表一樣，PV-19）
        ranged = blend(button, hi, 0.35)
        mid = line_color(pal)
        fm = self.fontMetrics()
        # 選到（打點游標在）行尾：畫在最後一個單位的右緣，還沒有時間的畫虛線（tap-flow §2.1）
        end_unit = tl.last_unit(sel) if sel is not None and sel[2] == "end" else None
        # x_of 攤開：每個方塊都要算，少一層呼叫
        label, t0, mpp = m["label"], tl.t0, tl.mpp
        for sp in tl.spans(int(t_left) - 1, int(t_right) + 1):
            lane, sub, track, line, unit, start, end, text, own_start, own_end, _unit_end = sp
            yl = rects.get(tl.core_lanes[lane][0]) if lane < len(tl.core_lanes) else None
            if yl is None:
                continue
            y, sub_h = yl
            x0, x1 = label + (start - t0) / mpp, label + (end - t0) / mpp
            r = QRectF(x0, y + sub * sub_h + 2, max(2.0, x1 - x0 - 1), sub_h - 4)
            picked = sel is not None and sel[0] == track and sel[1] == line and (sel[2] == unit or (unit == 0 and sel[2] == "head"))
            p.setBrush(hi if picked else (ranged if in_range(track, line, unit) else button))
            pen = QPen(mid, 1)
            if not own_start:
                pen.setStyle(Qt.PenStyle.DashLine)
            p.setPen(pen)
            p.drawRect(r)
            if r.width() > 12:
                p.setPen(pal.color(QPalette.ColorRole.HighlightedText if picked else QPalette.ColorRole.ButtonText))
                p.drawText(r.adjusted(3, 0, -2, 0), Qt.AlignmentFlag.AlignVCenter | Qt.AlignmentFlag.AlignLeft, fm.elidedText(text, Qt.TextElideMode.ElideRight, int(r.width() - 5)))
            if sel is not None and sel[2] == "end" and sel[0] == track and sel[1] == line and (unit is None or unit == end_unit):
                p.setPen(QPen(hi, 3, Qt.PenStyle.SolidLine if own_end else Qt.PenStyle.DotLine))
                p.drawLine(QPointF(x1 - 1, r.top()), QPointF(x1 - 1, r.bottom()))
        # 讀音列：點一塊＝選到那一段讀音、拖左緣改它的時間；選到的那一塊反白
        # 打點對象是讀音行、照全假名打點時游標也標在這裡：站是（種類, 第幾段），行尾標在最後一段的右緣
        alt = pal.color(QPalette.ColorRole.AlternateBase)
        spans = tl.reading_spans(int(t_left) - 1, int(t_right) + 1)
        tail = None
        if sel is not None and sel[2] in ("reading_end", "kana_end"):
            tail = max((s[6] for s in spans if s[0] == sel[0] and s[1] == sel[1] and s[6] is not None), default=None)
        for track, line, _unit, start, end, text, kana in spans:
            yl = rects.get(f"reading:{track}")
            if yl is None:
                continue
            y, sub_h = yl
            x0, x1 = label + (start - t0) / mpp, label + (end - t0) / mpp
            r = QRectF(x0, y + 2, max(2.0, x1 - x0 - 1), sub_h - 4)
            here = sel is not None and kana is not None and sel[0] == track and sel[1] == line
            picked = here and sel[2] in (("kana", kana), ("reading", kana))
            p.setBrush(hi if picked else alt)
            p.setPen(QPen(mid, 1))
            p.drawRect(r)
            if here and kana == tail:
                p.setPen(QPen(hi, 3))
                p.drawLine(QPointF(x1 - 1, r.top()), QPointF(x1 - 1, r.bottom()))
            if r.width() > 12:
                p.setPen(pal.color(QPalette.ColorRole.HighlightedText if picked else QPalette.ColorRole.Text))
                p.drawText(r.adjusted(3, 0, -2, 0), Qt.AlignmentFlag.AlignVCenter | Qt.AlignmentFlag.AlignLeft, fm.elidedText(text, Qt.TextElideMode.ElideRight, int(r.width() - 5)))

    # ------------------------------------------------------------------ 找

    def hit(self, pos):
        """(區域, 資料)：區域是 ruler、wave、lane、label；在方塊上時資料是 (span, 邊緣) 邊緣是 left、right 或 None。"""
        m = self.metrics()
        x, y = pos.x(), pos.y()
        if x < m["label"]:
            return ("label", None)
        if y < m["ruler"]:
            return ("ruler", None)
        if y < self.lanes_top():
            return ("wave", None)
        for lane, ly, h, sub_h in self.lane_rects():
            if not (ly <= y < ly + h):
                continue
            if lane[1] == "reading":
                # 讀音列：方塊是 (軌, 行, 單位, 開始, 結束, 文字, 站序)；靠近左緣可以拖（改那一段的時間）
                t = self.t_of(x)
                track = int(str(lane[0]).split(":", 1)[1])
                best = None
                for sp in self.tl.reading_spans(int(t - EDGE_PX * self.tl.mpp) - 2, int(t + EDGE_PX * self.tl.mpp) + 2):
                    if sp[0] != track or sp[6] is None:
                        continue
                    x0, x1 = self.x_of(sp[3]), self.x_of(sp[4])
                    if abs(x - x0) <= EDGE_PX:
                        best = (sp, "left")
                    elif x0 <= x <= x1 and best is None:
                        best = (sp, None)
                return ("reading", best)
            sub = int((y - ly) // sub_h)
            t = self.t_of(x)
            best = None
            for sp in self.tl.spans(int(t - EDGE_PX * self.tl.mpp) - 2, int(t + EDGE_PX * self.tl.mpp) + 2):
                if sp[0] >= len(self.tl.core_lanes) or self.tl.core_lanes[sp[0]][0] != lane[0] or sp[1] != sub:
                    continue
                x0, x1 = self.x_of(sp[5]), self.x_of(sp[6])
                # 翻譯、羅馬字一行一塊：左緣是行頭、右緣是行尾（§1.9）
                if abs(x - x0) <= EDGE_PX:
                    best = (sp, "left")
                elif sp[9] and abs(x - x1) <= EDGE_PX:
                    best = best or (sp, "right")
                elif x0 <= x <= x1 and best is None:
                    best = (sp, None)
            return ("lane", best)
        return ("lane", None)

    # ------------------------------------------------------------------ 滑鼠與鍵盤

    def mousePressEvent(self, e):
        self.setFocus(Qt.FocusReason.MouseFocusReason)
        if e.button() == Qt.MouseButton.MiddleButton:
            # 按住中鍵拖曳＝左右捲（studio-ergonomics §1）
            self._pan = {"x": e.position().x(), "t0": self.tl.t0}
            self.setCursor(Qt.CursorShape.ClosedHandCursor)
            return
        if e.button() != Qt.MouseButton.LeftButton:
            return super().mousePressEvent(e)
        area, data = self.hit(e.position())
        pos = e.position()
        tapping = self.tl.tapping_active()
        # Ctrl＋拖曳＝加一段（打點中不能多選）：按在方塊上也當成開始拖，不改選取
        add = bool(e.modifiers() & Qt.KeyboardModifier.ControlModifier) and not tapping
        if add and area in ("ruler", "wave", "lane"):
            lane = self.lane_at(pos.y()) if area == "lane" else None
            if area != "lane" or (lane is not None and lane[1] != "reading"):
                self._band = {"track": lane[0] if lane is not None else 0, "x": pos.x(), "x1": pos.x(), "moved": False, "seek": False, "add": True}
                return
        if area in ("ruler", "wave"):
            if tapping:
                self.seekRequested.emit(max(0.0, self.t_of(pos.x())))
                return
            self._band = {"track": 0, "x": pos.x(), "x1": pos.x(), "moved": False, "seek": True}
            return
        if area == "reading":
            if data is not None:
                sp, edge = data
                # 打點中照點那個單位（打點游標的規則不變）
                station = (sp[2] if sp[2] is not None else "head") if tapping else ("kana", sp[6])
                self.stationClicked.emit(sp[0], sp[1], station)
                if edge is not None and not tapping:
                    self._drag = {"span": (None, None, sp[0], sp[1]), "station": station, "x": pos.x(), "t": float(sp[3]), "t_from": float(sp[3]), "moved": False}
            return
        if area == "lane":
            lane = self.lane_at(pos.y())
            if data is not None:
                sp, edge = data
                station = self._station(sp, edge)
                self.stationClicked.emit(sp[2], sp[3], station)
                if edge is not None and not self.tl.source_locked():
                    t = sp[5] if edge == "left" else sp[6]
                    if edge == "right" and sp[10]:
                        station = ("unit_end", sp[4])
                    self._drag = {"span": sp, "station": station, "x": pos.x(), "t": float(t), "t_from": float(t), "moved": False}
                    return
            if lane is not None and lane[1] != "reading" and not tapping:
                self._band = {"track": lane[0], "x": pos.x(), "x1": pos.x(), "moved": False, "seek": False}

    def lane_at(self, y):
        for lane, ly, h, _sub in self.lane_rects():
            if ly <= y < ly + h:
                return lane
        return None

    @staticmethod
    def _station(sp, edge):
        """點這裡選到哪一站；單位自己的結束（行中的停頓，sp[10]）沒有站，選那個單位。"""
        if edge == "right" and not sp[10]:
            return "end"
        return "head" if sp[4] is None else sp[4]

    def mouseMoveEvent(self, e):
        pos = e.position()
        if self._pan is not None:
            self.tl.scroll_to(self._pan["t0"] - (pos.x() - self._pan["x"]) * self.tl.mpp, manual=True)
            return
        b = self._band
        if b is not None:
            if not b["moved"] and abs(pos.x() - b["x"]) < DRAG_PX:
                return
            b["moved"] = True
            b["x1"] = pos.x()
            self.update()
            return
        d = self._drag
        if d is not None:
            if not d["moved"] and abs(pos.x() - d["x"]) < DRAG_PX:
                return
            d["moved"] = True
            d["t"] = self.tl.snap(max(0.0, d["t_from"] + (pos.x() - d["x"]) * self.tl.mpp))
            self.dragMoved.emit(float(d["t"]))
            self.update()
            return
        area, data = self.hit(pos)
        edge = data[1] if area in ("lane", "reading") and data is not None and not self.tl.source_locked() else None
        self.setCursor(Qt.CursorShape.SizeHorCursor if edge else Qt.CursorShape.ArrowCursor)

    def mouseReleaseEvent(self, e):
        if self._pan is not None and e.button() == Qt.MouseButton.MiddleButton:
            self._pan = None
            self.setCursor(Qt.CursorShape.ArrowCursor)
            return
        b, self._band = self._band, None
        if b is not None and e.button() == Qt.MouseButton.LeftButton:
            if b["moved"]:
                a, z = sorted((self.t_of(b["x"]), self.t_of(b["x1"])))
                (self.bandAdded if b.get("add") else self.bandSelected).emit(b["track"], max(0.0, a), max(0.0, z))
            elif b["seek"]:
                self.seekRequested.emit(max(0.0, self.t_of(b["x"])))
            self.update()
            return
        d, self._drag = self._drag, None
        if d is not None and d["moved"] and e.button() == Qt.MouseButton.LeftButton:
            sp = d["span"]
            self.stationDragged.emit(sp[2], sp[3], d["station"], round(d["t"]))
        self.update()

    def keyPressEvent(self, e):
        if e.key() == Qt.Key.Key_Escape and (self._drag is not None or self._band is not None):
            self._drag = None
            self._band = None
            self.update()
            return
        super().keyPressEvent(e)

    def wheelEvent(self, e):
        """studio-ergonomics §1、§4：Ctrl＝縮放、Shift＝左右捲、Alt＝波形高度、不加修飾鍵照選項（預設上下捲）、觸控板左右滑＝左右捲。"""
        dx, dy = e.angleDelta().x(), e.angleDelta().y()
        if not dx and not dy:
            # 只有像素量的事件（macOS 的觸控板）：一像素當一個單位
            dx, dy = e.pixelDelta().x(), e.pixelDelta().y()
        mods = e.modifiers()
        x = e.position().x()
        d = dy or dx
        if mods & Qt.KeyboardModifier.ControlModifier:
            # 照滾動量連續縮放：滑鼠一格（120）＝一個 ZOOM_STEP；高解析度滾輪、觸控板（Windows 的捏合也是 Ctrl＋滾輪）
            # 每次只送一小段，照比例縮——不能每個事件都算一整格，不然觸控板一撥會連跳十幾格
            if d:
                self.tl.zoom(ZOOM_STEP ** (d / 120), self.t_of(x), toast_x=x)
        elif mods & Qt.KeyboardModifier.ShiftModifier:
            # Windows 送的是垂直量、macOS 由系統換成水平量：兩種都當左右捲
            self.tl.scroll_h(d)
        elif mods & Qt.KeyboardModifier.AltModifier:
            # Qt 在 Windows 把 Alt＋滾輪換成水平量：兩種都算
            self.tl.zoom_wave(d / 120, x)
            self._keep_out_of_menu_bar(e)
        elif dx and abs(dx) > abs(dy):
            # 觸控板左右滑
            self.tl.scroll_h(dx)
        elif dy:
            mode = self.tl.wheel_mode
            if mode == "zoom":
                self.tl.zoom(ZOOM_STEP ** (dy / 120), self.t_of(x), toast_x=x)
            elif mode == "horizontal":
                self.tl.scroll_h(dy)
            else:
                self.tl.scroll_v(-dy / 4)
        e.accept()

    def _keep_out_of_menu_bar(self, e):
        """Alt＋滾輪之後放開 Alt 不可跳進選單列：選單列只在「按 Alt、放開，中間沒有別的事」時拿焦點，滾輪不算在內——
        補一則沒有位移的滑鼠移動。"""
        none = Qt.MouseButton.NoButton
        QCoreApplication.sendEvent(self, QMouseEvent(QEvent.Type.MouseMove, e.position(), e.globalPosition(), none, none, e.modifiers()))

    def contextMenuEvent(self, e):
        # 選單鍵、Shift+F10：開在選到的方塊上，看不到它時開在播放頭上（studio-ui §3.2「位置對齊選取處」）
        pos = self.key_point() if e.reason() == QContextMenuEvent.Reason.Keyboard else e.pos()
        # S24：列名與列內空白處要知道是哪一條軌
        self.tl.context_lane = self.lane_at(pos.y())
        self.tl.context_menu(self.hit(pos), self.t_of(pos.x()), self.mapToGlobal(pos))

    def key_point(self):
        """選到的方塊的中間；看不到時是播放頭在時間尺上的位置（也看不到就在畫面中間）。"""
        left = self.metrics()["label"]
        sel = self.tl.selection()
        if sel is not None:
            for sp in self.tl.spans(int(self.t_of(left)), int(self.t_of(self.width()))):
                if (sp[2], sp[3]) != tuple(sel[:2]) or (isinstance(sel[2], int) and sp[4] != sel[2]) or sp[0] >= len(self.tl.core_lanes):
                    continue
                for lane, y, h, sub_h in self.lane_rects():
                    at = y + (sp[1] + 0.5) * sub_h
                    if lane[0] == self.tl.core_lanes[sp[0]][0] and y <= at < min(y + h, self.height()):
                        x0, x1 = max(float(left), self.x_of(sp[5])), min(float(self.width()), self.x_of(sp[6]))
                        if x1 > x0:
                            return QPoint(int((x0 + x1) / 2), int(at))
        x = self.x_of(self.tl.transport.position_ms())
        return QPoint(int(x if left <= x < self.width() else (left + self.width()) / 2), int(self.metrics()["ruler"] / 2))

    def resizeEvent(self, e):
        super().resizeEvent(e)
        self.tl.layout_changed()


class Timeline(QWidget):
    """時間軸面板：畫面＋捲軸，接到文件、編輯、播放。"""

    def __init__(self, win, document, registry, editing, transport, settings=None):
        super().__init__()
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.transport = transport
        self.settings = settings
        loaded = settings.load() if settings is not None else None
        self.follow_mode = follow_mode(loaded)
        self.wheel_mode = wheel_mode(loaded)
        # 手動捲動的時間（monotonic 秒；跟隨播放頭暫停用）
        self._manual = None
        # 縮放碰到上下限時只提示一次（"in"／"out"／None）
        self._limit_hint = None
        lanes_opt = (loaded.get("editor.track_lanes") if loaded is not None else None) or {}
        self.show_simultaneous = bool(lanes_opt.get("simultaneous", True))
        self.show_translation = bool(lanes_opt.get("translation", True))
        self.show_reading = bool(lanes_opt.get("reading", True))
        self.snap_zero = bool(loaded.get("editor.snap_zero_crossing", False)) if loaded is not None else False
        # 波形的高度放大幾倍（Alt＋滾輪；只改顯示、不記住）
        self.wave_gain = 1.0
        self.t0 = 0.0
        self.mpp = 20.0
        self.v_offset = 0
        self.playhead = None
        # 畫面上的軌道（含讀音列）；core_lanes 是核心的軌道（方塊的 lane 序號照它）
        self.lanes = []
        self.core_lanes = []
        self._spans_key = None
        self._spans = []
        self._reading_key = None
        self._reading_spans = []
        self._tiles = {}
        self._tile_audio = None
        self.view = TimelineView(self)
        self.hbar = QScrollBar(Qt.Orientation.Horizontal)
        self.hbar.setObjectName("timeline.hbar")
        self.hbar.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.hbar.valueChanged.connect(lambda v: self.scroll_to(v, from_bar=True))
        self.vbar = QScrollBar(Qt.Orientation.Vertical, self.view)
        self.vbar.setObjectName("timeline.vbar")
        self.vbar.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.vbar.valueChanged.connect(self._set_v)
        col = QVBoxLayout(self)
        col.setContentsMargins(0, 0, 0, 0)
        col.setSpacing(0)
        col.addWidget(self.view, 1)
        col.addWidget(self.hbar)
        # 音檔遺失、載入失敗時的按鈕（studio-ui §1.7）
        self.action_button = QToolButton(self.view)
        self.action_button.setObjectName("timeline.audioAction")
        self.action_button.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        self.action_button.clicked.connect(self._audio_action)
        self.action_button.hide()
        # 縮放列（右上角常駐）與縮放時浮出的顯示範圍
        self.zoom_bar = ZoomBar(self)
        self.toast = ZoomToast(self.view)
        self._prerender = QTimer(self)
        self._prerender.setSingleShot(True)
        self._prerender.setInterval(0)
        self._prerender.timeout.connect(self._prerender_next)

        self.view.stationClicked.connect(editing.on_click)
        self.view.stationDragged.connect(self._dragged)
        # 停著時聽得到拖到的那個位置（tap-flow §3.3；`editor.drag_audition`，預設開）
        self._heard = (0.0, None)
        self.view.dragMoved.connect(self._drag_moved)
        self.view.seekRequested.connect(transport.seek_or_mark)
        self.view.bandSelected.connect(self.select_band)
        self.view.bandAdded.connect(lambda t, a, z: self.select_band(t, a, z, add=True))
        transport.positionChanged.connect(self.on_position)
        transport.playingChanged.connect(self._on_playing)
        transport.audioChanged.connect(self.on_audio)
        editing.applied.connect(self.on_applied)
        document.sessionChanged.connect(self.on_session)
        editing.add_surface(self.view)
        transport.add_surface(self.view)
        self._connect_commands()
        self.on_session()

    # ------------------------------------------------------------------ 指令

    def _connect_commands(self):
        reg = self.reg

        def on(cid, fn):
            reg.action(cid).triggered.connect(fn)

        on("view.timeline.in", lambda: self.zoom(ZOOM_STEP))
        on("view.timeline.out", lambda: self.zoom(1 / ZOOM_STEP))
        on("view.timeline.fit", self.fit)
        on("view.timeline.zoomSelection", self.zoom_selection)
        for mode in FOLLOW_MODES:
            a = reg.action(f"view.timeline.follow.{mode}")
            a.setChecked(mode == self.follow_mode)
            a.triggered.connect(lambda _c=False, m=mode: self.set_follow(m))
        # 鍵盤捲動（指令面：只在時間軸有焦點時；←／→ 照舊是單位移動）
        for cid, fn in (
            ("view.timeline.scroll.left", lambda: self.scroll_page(-SCROLL_FRACTION)),
            ("view.timeline.scroll.right", lambda: self.scroll_page(SCROLL_FRACTION)),
            ("view.timeline.scroll.pageLeft", lambda: self.scroll_page(-1.0)),
            ("view.timeline.scroll.pageRight", lambda: self.scroll_page(1.0)),
            ("view.timeline.scroll.start", lambda: self.scroll_to(0.0, manual=True)),
            ("view.timeline.scroll.end", lambda: self.scroll_to(self.duration() - self.view.view_ms(), manual=True)),
        ):
            on(cid, fn)
            reg.surface(cid, self.view)
        sim = reg.action("view.timeline.lanes.simultaneous")
        sim.setChecked(self.show_simultaneous)
        sim.toggled.connect(lambda on_: self._set_lanes(simultaneous=on_))
        tr = reg.action("view.timeline.lanes.translation")
        tr.setChecked(self.show_translation)
        tr.toggled.connect(lambda on_: self._set_lanes(translation=on_))
        zc = reg.action("view.timeline.snap.zeroCrossing")
        zc.setChecked(self.snap_zero)
        zc.toggled.connect(lambda on_: setattr(self, "snap_zero", bool(on_)))
        rd = reg.action("view.timeline.lanes.reading")
        rd.setChecked(self.show_reading)
        rd.toggled.connect(lambda on_: self._set_lanes(reading=on_))

    def set_follow(self, mode):
        """跟隨播放頭的方式（翻頁／置中／不跟隨），記在設定 `[editor] timeline_follow`。"""
        if mode not in FOLLOW_MODES:
            return
        self.follow_mode = mode
        self._manual = None
        for m in FOLLOW_MODES:
            self.reg.action(f"view.timeline.follow.{m}").setChecked(m == mode)
        self.zoom_bar.sync()
        if self.settings is not None:
            saved = self.settings.save({"editor.timeline_follow": mode})
            if not saved.ok:
                self.win.statusBar().showMessage(translate("Timeline", "設定未能儲存（{0}）。").format(saved.code), 4000)

    def reload_settings(self):
        """選項改了之後（studio-ergonomics §5 E-2：時間軸的滾輪、跟隨播放頭）。"""
        loaded = self.settings.load() if self.settings is not None else None
        self.wheel_mode = wheel_mode(loaded)
        mode = follow_mode(loaded)
        if mode != self.follow_mode:
            self.follow_mode = mode
            for m in FOLLOW_MODES:
                self.reg.action(f"view.timeline.follow.{m}").setChecked(m == mode)
            self.zoom_bar.sync()

    def _on_playing(self, playing):
        # 按播放＝回復跟隨
        if playing:
            self._manual = None

    def _follow_paused(self):
        if self._manual is None:
            return False
        if time.monotonic() - self._manual >= FOLLOW_IDLE_S:
            self._manual = None
            return False
        return True

    def _set_lanes(self, simultaneous=None, translation=None, reading=None):
        if simultaneous is not None:
            self.show_simultaneous = bool(simultaneous)
        if translation is not None:
            self.show_translation = bool(translation)
        if reading is not None:
            self.show_reading = bool(reading)
        self.relayout()

    # ------------------------------------------------------------------ 資料

    def _opts(self):
        data = self.transport.data
        return {
            "simultaneous": self.show_simultaneous,
            "translation": self.show_translation,
            "duration_ms": data.duration_ms if data is not None else None,
        }

    def spans(self, t0, t1):
        s = self.doc.session
        # 同一幀裡重複的查詢不重算（畫與找共用）
        key = (id(s), self._revision, t0, t1, self.show_simultaneous, self.show_translation, self.transport.data is not None)
        if key != self._spans_key:
            self._spans_key = key
            self._spans = s.timeline_spans(t0, t1, **self._opts())
        return self._spans

    def snap(self, t):
        """拖曳的時間：開著「吸附 ▸ 波形零交越」而且有音檔時，吸到前後 SNAP_MS 內最近的零交越（PV-66）。"""
        data = self.transport.data
        if not self.snap_zero or data is None:
            return t
        z = data.zero_crossing(t, SNAP_MS)
        return t if z is None else z

    def reading_spans(self, t0, t1):
        """讀音列的方塊（studio-ui §1.9）：`[(軌, 行, 單位, 開始, 結束, 文字)]`。"""
        if not self.show_reading:
            return []
        s = self.doc.session
        key = (id(s), self._revision, t0, t1, self.show_simultaneous, self.transport.data is not None)
        if key != self._reading_key:
            self._reading_key = key
            data = self.transport.data
            self._reading_spans = s.timeline_reading_spans(
                t0, t1, simultaneous=self.show_simultaneous, duration_ms=data.duration_ms if data is not None else None
            )
        return self._reading_spans

    def selection(self):
        return self.doc.session.selection

    def last_unit(self, sel):
        """選到的那一行最後一個單位是第幾個（沒有單位時 None）。"""
        s = self.doc.session
        r = s.row_of_line(sel[1])
        n = len(s.rows(r, r + 1)[0][7]) if r is not None else 0
        return n - 1 if n else None

    def tapping_active(self):
        """不能在時間軸上改時間、拉範圍：打點中，或原始碼模式中（切回來時整份照原始碼換上）。"""
        if self.source_locked():
            return True
        tapping = getattr(self.editing, "tapping", None)
        return tapping is not None and tapping.active

    def source_locked(self):
        """原始碼模式中不能拖時間（切回歌詞表時整份照原始碼換上，拖的會被蓋掉）。"""
        return source_mode.locked(self.win)

    def range_units(self):
        """範圍裡的方塊：回傳 f(軌, 行, 單位) → 在不在範圍裡（畫的時候每個方塊都要問，先算好；多段選取時每段都算）。"""
        r = merged_range(self.doc.session)
        if r is None:
            return lambda _t, _l, _u: False
        track, lines = r

        def inside(t, line, unit):
            if t != track or line not in lines:
                return False
            spans = lines[line]
            return not spans or unit is None or any(a <= unit <= b for a, b in spans)

        return inside

    def select_band(self, track, t_a, t_b, add=False):
        """拖曳出的選取範圍（S10）：那條軌（0＝主軌）在 t_a～t_b 碰到的單位（開始早於結尾、結束晚於開頭；PV-36）。
        `add`：Ctrl＋拖曳，加成另一段（不連續的多段選取；目前的選取收成其他段）。"""
        s = self.doc.session
        if track == 0:
            main = next((lane for lane in self.lanes if lane[1] == "main"), None)
            if main is None:
                return
            track = main[0]
        hits = [sp for sp in self.spans(int(t_a) - 1, int(t_b) + 1) if sp[2] == track and sp[4] is not None and sp[5] <= t_b and sp[6] >= t_a]
        if not hits:
            self.win.statusBar().showMessage(translate("Timeline", "這段時間裡沒有單位。"), 3000)
            return
        hits.sort(key=lambda sp: (s.row_of(sp[2], sp[3]) or 0, sp[4]))
        first, last = hits[0], hits[-1]
        if add:
            self.editing._apply(s.drag_segment(first[2:5], last[2:5], fresh=True), select_only=True)
            return
        self.editing._apply(s.select(first[2], first[3], first[4]), select_only=True)
        self.editing._apply(s.select_to(last[2], last[3], last[4]), select_only=True)

    def duration(self):
        data = self.transport.data
        if data is not None:
            return float(data.duration_ms)
        ext = self.doc.session.timeline_extent(**self._opts())
        return float(ext[1]) + 2000.0 if ext is not None else 60_000.0

    def loop(self):
        return self.transport.loop_a, self.transport.loop_b

    def loop_on(self):
        return self.reg.action("play.loop.enable").isChecked()

    def has_wave(self):
        return self.transport.data is not None

    def empty_text(self):
        t = self.transport
        ref = self.doc.session.audio()
        name = (ref or {}).get("file_name") or ""
        if t.state == "loading":
            return translate("Timeline", "載入音訊中…")
        if t.state == "missing":
            return translate("Timeline", "音檔遺失：{0}").format(name)
        if t.state == "failed" and t.failure is not None:
            return translate("Timeline", "音訊載入失敗：{0}（{1}）").format(*t.failure)
        if t.state == "failed" and ref is not None:
            return translate("Timeline", "音訊載入失敗：{0}").format(name)
        return translate("Timeline", "尚未載入音訊（Ctrl+Shift+O）")

    def tile(self, k, height):
        data = self.transport.data
        if data is None:
            return None
        dpr = self.view.devicePixelRatioF()
        key = (self.mpp, k, height, dpr, self.wave_gain)
        pm = self._tiles.get(key)
        if pm is None:
            pm = self._render_tile(data, k, height, dpr)
            self._tiles[key] = pm
            if len(self._tiles) > TILE_CACHE:
                # 最舊的先丟（dict 照放進去的順序）
                self._tiles.pop(next(iter(self._tiles)))
        return pm

    def _render_tile(self, data, k, height, dpr):
        pal = self.view.palette()
        base = pal.color(QPalette.ColorRole.Base)
        fg = blend(base, pal.color(QPalette.ColorRole.Text), 0.55)
        w, h = int(TILE * dpr), int(height * dpr)
        t_a = k * TILE * self.mpp
        raw = data.waveform(t_a, t_a + TILE * self.mpp, (w, h), (fg.rgba(), base.rgba()), self.wave_gain)
        img = QImage(raw, w, h, w * 4, QImage.Format.Format_ARGB32).copy()
        pm = QPixmap.fromImage(img)
        pm.setDevicePixelRatio(dpr)
        return pm

    def _prerender_next(self):
        """播放中先畫右邊下一塊磚（每次一塊）。"""
        if self.transport.data is None:
            return
        m = self.view.metrics()
        k = int(self.view.t_of(self.view.width()) // (TILE * self.mpp)) + 1
        key = (self.mpp, k, m["wave"], self.view.devicePixelRatioF(), self.wave_gain)
        if key not in self._tiles:
            self.tile(k, m["wave"])

    # ------------------------------------------------------------------ 事件

    _revision = 0

    def on_session(self):
        self._revision += 1
        self.playhead = None
        self.relayout()
        self.fit()

    def on_applied(self, _cs=None):
        self._revision += 1
        self.relayout()

    def on_audio(self):
        self._tiles.clear()
        self._revision += 1
        self.relayout()
        if self.transport.data is not None:
            self.fit()
        self._update_action_button()

    def relayout(self):
        self.core_lanes = self.doc.session.timeline_lanes(**self._opts())
        self.lanes = list(self.core_lanes)
        self._reading_key = None
        if self.show_reading:
            # 主軌與同時歌詞軌有讀音時，它下面多一列讀音（studio-ui §1.1、§1.9；沒有讀音的軌不佔空間）
            data = self.transport.data
            with_reading = {
                sp[0]
                for sp in self.doc.session.timeline_reading_spans(
                    0, 2**31 - 1, simultaneous=self.show_simultaneous, duration_ms=data.duration_ms if data is not None else None
                )
            }
            out = []
            for lane in self.core_lanes:
                out.append(lane)
                if lane[1] in ("main", "simultaneous") and lane[0] in with_reading:
                    out.append((f"reading:{lane[0]}", "reading", lane[2], 1))
            self.lanes = out
        self._spans_key = None
        self.layout_changed()
        self.view.update()

    def layout_changed(self):
        # 縱向：軌道比面板高時才有捲軸
        over = max(0, self.view.content_height() - self.view.height())
        self.vbar.setRange(0, over)
        self.vbar.setPageStep(max(1, self.view.height()))
        self.vbar.setVisible(over > 0)
        self.vbar.setGeometry(self.view.width() - self.vbar.sizeHint().width(), self.view.lanes_top(), self.vbar.sizeHint().width(), max(0, self.view.height() - self.view.lanes_top()))
        self.v_offset = min(self.v_offset, over)
        self._sync_hbar()
        self._update_action_button()
        self.place_zoom_bar()

    def place_zoom_bar(self):
        """縮放列放在時間尺那一列的右邊（藍圖 bp-ergo-timeline-zoom）。"""
        bar = getattr(self, "zoom_bar", None)
        if bar is None:
            return
        bar.setFixedHeight(self.view.metrics()["ruler"])
        bar.adjustSize()
        bar.move(max(self.view.metrics()["label"], self.view.width() - bar.width()), 0)
        bar.raise_()

    def _sync_hbar(self):
        total = self.duration()
        page = self.view.view_ms()
        self.hbar.blockSignals(True)
        self.hbar.setRange(0, int(max(0.0, total - page)))
        self.hbar.setPageStep(int(page))
        self.hbar.setSingleStep(max(1, int(page / 10)))
        self.hbar.setValue(int(self.t0))
        self.hbar.blockSignals(False)
        bar = getattr(self, "zoom_bar", None)
        if bar is not None:
            bar.sync()

    def _set_v(self, v):
        self.v_offset = int(v)
        self.view.update()

    def scroll_v(self, dy):
        self.vbar.setValue(int(self.vbar.value() + dy))

    def scroll_to(self, t0, from_bar=False, manual=False):
        """`manual`：使用者自己捲的（滾輪、中鍵拖曳、捲軸、鍵盤）——跟隨播放頭暫停一下。"""
        if manual or from_bar:
            self._manual = time.monotonic()
        page = self.view.view_ms()
        t0 = max(0.0, min(float(t0), max(0.0, self.duration() - page * 0.5)))
        if t0 == self.t0:
            return
        self.t0 = t0
        if not from_bar:
            self._sync_hbar()
        self.view.update()

    def scroll_h(self, delta):
        """左右捲：滾動量 120＝80 像素（照比例；正值往前＝往左）。"""
        if delta:
            self.scroll_to(self.t0 - delta / 120 * 80 * self.mpp, manual=True)

    def scroll_page(self, fraction):
        """鍵盤捲動：往右（正）或往左（負）捲幾成寬。"""
        self.scroll_to(self.t0 + fraction * self.view.view_ms(), manual=True)

    def plot_width(self):
        return max(50, self.view.width() - self.view.metrics()["label"] - 8)

    def mpp_range(self):
        """(最細, 最粗) 的每像素毫秒：1 秒佔滿整個寬～整首符合視窗（很短的檔兩者取大）。"""
        width = self.plot_width()
        lo = max(MIN_MPP, FINEST_MS / width)
        hi = min(MAX_MPP, max(lo, self.duration() / width))
        return lo, hi

    def set_mpp(self, mpp, around=None, toast_x=None):
        """縮放到指定的每像素毫秒（照範圍夾住）；`around` 那一刻縮放前後留在同一個像素。"""
        if around is None:
            ph = self.playhead
            vis = ph is not None and self.t0 <= ph <= self.t0 + self.view.view_ms()
            around = ph if vis else self.t0 + self.view.view_ms() / 2
        lo, hi = self.mpp_range()
        target = mpp
        mpp = max(lo, min(hi, mpp))
        if target < lo * 0.999 or target > hi * 1.001:
            self._hint_limit("in" if target < lo else "out")
        else:
            self._limit_hint = None
        if math.isclose(mpp, self.mpp, rel_tol=1e-9):
            return
        x = self.view.x_of(around)
        self.mpp = mpp
        # 縮放後同一個時間留在同一個像素
        self.t0 = max(0.0, around - (x - self.view.metrics()["label"]) * mpp)
        self._sync_hbar()
        self.view.update()
        if toast_x is not None:
            self.toast.show_at(translate("Timeline", "顯示 {0}").format(range_text(self.view.view_ms())), toast_x)

    def zoom_wave(self, notches, toast_x):
        """波形的高度（studio-ergonomics §1）：一格 ×1.25，1～16 倍；小聲的段落看得清楚，時間與聲音不變。"""
        gain = min(WAVE_GAIN_MAX, max(1.0, self.wave_gain * ZOOM_STEP**notches))
        if gain != self.wave_gain:
            self.wave_gain = gain
            self.view.update()
        self.toast.show_at(translate("Timeline", "波形高度 {0} 倍").format(f"{gain:.1f}"), toast_x)

    def zoom(self, factor, around=None, toast_x=None):
        if factor > 0:
            self.set_mpp(self.mpp / factor, around, toast_x)

    def _hint_limit(self, which):
        if self._limit_hint == which:
            return
        self._limit_hint = which
        text = (
            translate("Timeline", "時間軸已經放到最大（1 秒佔滿整個寬）。")
            if which == "in"
            else translate("Timeline", "時間軸已經縮到整首。")
        )
        self.win.statusBar().showMessage(text, 3000)

    def fit(self):
        self.mpp = self.mpp_range()[1]
        self.t0 = 0.0
        self._sync_hbar()
        self.view.update()

    def zoom_selection(self):
        """放大到選取範圍；沒有範圍時放大到選取的那一行。"""
        sel = self.selection()
        if sel is None:
            self.win.statusBar().showMessage(translate("Timeline", "先選一個單位或行。"), 3000)
            return
        s = self.doc.session
        if s.selection_range() is not None:
            data = self.transport.data
            try:
                a, b = s.selection_span(data.duration_ms if data is not None else None)
            except karastella.EditRefused:  # 選取的開頭沒有時間：照整行
                a = b = None
            if a is not None:
                b = float(b if b is not None else a + 2000)
                spans = [(None, None, None, None, None, float(a), b)]
            else:
                spans = []
        else:
            spans = []
        if not spans:
            spans = [sp for sp in s.timeline_spans(0, 1 << 40, **self._opts()) if sp[2] == sel[0] and sp[3] == sel[1]]
        if not spans:
            self.win.statusBar().showMessage(translate("Timeline", "選到的行沒有時間。"), 3000)
            return
        a, b = min(sp[5] for sp in spans), max(sp[6] for sp in spans)
        lo, hi = self.mpp_range()
        self.mpp = max(lo, min(hi, max(200.0, (b - a) * 1.2) / self.plot_width()))
        span = self.mpp * self.plot_width()
        self.t0 = max(0.0, a - (span - (b - a)) / 2)
        self._sync_hbar()
        self.view.update()

    def on_position(self, ms):
        self.playhead = float(ms)
        if self.follow_mode != "off" and self.transport.playing and not self._follow_paused():
            page = self.view.view_ms()
            if self.follow_mode == "center":
                self.scroll_to(ms - page / 2)
            elif not (self.t0 <= ms <= self.t0 + page * FOLLOW_AT):
                self.scroll_to(ms - page * FOLLOW_TO)
            # 閒置空檔先畫下一塊磚
            self._prerender.start()
        self.view.update()

    def _drag_moved(self, ms):
        import time

        at, was = self._heard
        now = time.monotonic()
        if was == ms or now - at < AUDITION_EVERY_S:
            return
        settings = getattr(self.editing.win, "settings_store", None)
        if settings is not None and settings.load().get("editor.drag_audition") is False:
            return
        self._heard = (now, ms)
        self.transport.audition(ms)

    def _dragged(self, track, line, station, ms):
        self.editing.drag_to(track, line, station, ms)

    # ------------------------------------------------------------------ 音檔遺失、失敗

    def _update_action_button(self):
        t = self.transport
        b = self.action_button
        if t.data is None and t.state == "missing":
            b.setText(translate("Timeline", "重新定位音訊…"))
        elif t.data is None and t.state == "failed" and self.doc.session.audio() is not None:
            b.setText(translate("Timeline", "重試"))
        else:
            b.hide()
            return
        m = self.view.metrics()
        b.adjustSize()
        b.move(int(m["label"] + 8), int(m["ruler"] + m["wave"] - b.height() - 4))
        b.show()

    def _audio_action(self):
        if self.transport.state == "missing":
            self.reg.action("file.relinkAudio").trigger()
        else:
            self.transport.retry()

    # ------------------------------------------------------------------ 右鍵選單（studio-ui §3.2）

    def context_menu(self, hit, t, global_pos):
        menu = self.build_context_menu(hit, t)
        if not menu.isEmpty():
            menu.exec(global_pos)

    def build_context_menu(self, hit, t):
        """右鍵選單（S8、S9、S11、S24）；在方塊上時先選到那裡。"""
        area, data = hit
        reg = self.reg
        menu = QMenu(self.view)
        self.transport.context_ms = max(0.0, t)
        a, b = self.loop()
        in_loop = area in ("ruler", "wave") and a is not None and b is not None and a <= t <= b
        if self._in_range_at(area, data, t):
            # S10：拖曳出的選取範圍（不改選取）
            for cid in (
                "play.selection",
                "play.loop.selection",
                None,
                "view.timeline.zoomSelection",
                None,
                "tag.distribute",
                "tag.shift",
                "tag.scale",
                "tag.clear",
            ):
                self._add(menu, cid)
            return menu
        if area == "lane" and data is not None:
            # S9：單位方塊（S2 不含文字類的項目）
            sp, edge = data
            self.editing.on_click(sp[2], sp[3], TimelineView._station(sp, edge))
            for cid in ("play.selection", "play.toSelection", None, "tag.setToPlayhead"):
                self._add(menu, cid)
            nudge = getattr(self.win, "menus", {}).get("menu.tag.nudge")
            if nudge is not None:
                menu.addMenu(nudge)
            for cid in (
                "tag.setTime",
                "tag.shift",
                "tag.clear",
                None,
                "lyric.seg.merge",
                "lyric.seg.mergePrev",
                "lyric.seg.split",
                None,
            ):
                self._add(menu, cid)
            subs = getattr(self.win, "menus", {})
            tidying = getattr(self.win, "tidying", None)
            fillable = tidying is not None and tidying.fillable_here()
            for name in ("menu.lyric.mark", None, "menu.tag.fill" if fillable else None, None):
                if name is None:
                    menu.addSeparator()
                elif subs.get(name) is not None:
                    menu.addMenu(subs[name])
            for cid in ("edit.copy", "edit.copyTimes", "edit.pasteTimes", "edit.selectLine"):
                self._add(menu, cid)
        elif in_loop:
            # S11：A-B 循環區
            for cid in ("play.loop.enable", "play.loop.clear", "play.loop.line"):
                self._add(menu, cid)
        else:
            # S8：時間尺或波形空白處；S24：列名與列內空白處
            for cid in ("context.playHere", "context.playheadHere"):
                self._add(menu, cid)
            if area in ("ruler", "wave"):
                menu.addSeparator()
                for cid in ("context.loopAHere", "context.loopBHere", "play.loop.clear"):
                    self._add(menu, cid)
            sub = getattr(self.win, "menus", {}).get("menu.view.timeline")
            if sub is not None:
                menu.addSeparator()
                menu.addMenu(sub)
            # S24：同時歌詞列有顯示同時歌詞軌 ▸、翻譯（羅馬字）列有顯示翻譯軌 ▸
            lane = getattr(self, "context_lane", None) if area in ("lane", "label") else None
            kind = lane[1] if lane is not None else None
            view = {"simultaneous": "menu.view.simultaneous", "translation": "menu.view.translation", "romanization": "menu.view.translation"}.get(kind)
            vmenu = getattr(self.win, "menus", {}).get(view) if view else None
            if vmenu is not None:
                menu.addSeparator()
                menu.addMenu(vmenu)
            # S24：同時歌詞、翻譯、羅馬字列另有軌 ▸（和歌詞表 S5、S23 同一份；讀音列沒有）——先選到這條軌上、點的位置附近的那一行，
            # 軌的指令才作用在這條軌（軌是空的時不放）
            track_menu = getattr(self.win, "menus", {}).get("menu.lyric.track")
            if kind in ("simultaneous", "translation", "romanization") and track_menu is not None and self._select_lane_line(lane[0], t):
                menu.addSeparator()
                menu.addMenu(track_menu)
            if area in ("ruler", "wave") and reg.action("file.relinkAudio").isEnabled():
                menu.addSeparator()
                self._add(menu, "file.relinkAudio")
        return menu

    def _select_lane_line(self, track, t):
        """選到 `track` 上、時間 `t` 那裡的行（行頭在 `t` 以前的最後一行；都在後面時第一行）。軌是空的時回 False。"""
        s = self.doc.session
        rows = [r for r in s.rows(0, s.row_count()) if r[1] == track and r[0] != "reading"]
        if not rows:
            return False
        before = [r for r in rows if r[5] is not None and r[5] <= t]
        r = before[-1] if before else rows[0]
        self.editing.on_click(r[1], r[2], "head")
        return True

    def _in_range_at(self, area, data, t):
        """右鍵的位置在選取範圍上：範圍裡的方塊，或時間尺、波形上範圍的時間裡。"""
        s = self.doc.session
        if s.selection_range() is None:
            return False
        if area == "lane":
            return data is not None and self.range_units()(data[0][2], data[0][3], data[0][4])
        if area in ("ruler", "wave"):
            dataa = self.transport.data
            try:
                a, b = s.selection_span(dataa.duration_ms if dataa is not None else None)
            except karastella.EditRefused:  # 選取的開頭沒有時間
                return False
            return a <= t <= (b if b is not None else a)
        return False

    def _add(self, menu, cid):
        if cid is None:
            menu.addSeparator()
        elif cid in self.reg.ids():
            menu.addAction(self.reg.action(cid))


def follow_mode(loaded):
    """`[editor] timeline_follow`；沒寫時照舊讀 `follow_playhead`（true＝翻頁、false＝不跟隨）。"""
    if loaded is None:
        return "page"
    mode = loaded.get("editor.timeline_follow")
    if mode in FOLLOW_MODES:
        return mode
    return "page" if loaded.get("editor.follow_playhead", True) else "off"


def wheel_mode(loaded):
    """`[editor] timeline_wheel`：不加修飾鍵的滾輪（預設上下捲）。"""
    mode = loaded.get("editor.timeline_wheel") if loaded is not None else None
    return mode if mode in WHEEL_MODES else "vertical"


def range_text(ms):
    """顯示範圍的寫法：一分鐘內寫秒（10 秒內一位小數），以上寫 m:ss。"""
    s = ms / 1000.0
    if s < 9.95:
        return translate("Timeline", "{0} 秒").format(f"{s:.1f}")
    if s < 59.5:
        return translate("Timeline", "{0} 秒").format(f"{s:.0f}")
    whole = round(s)
    return f"{whole // 60}:{whole % 60:02d}"


def parse_range(text):
    """縮放列打的顯示範圍（秒）：`3.2`、`3.2 秒`、`3.2s`、`1:30`；看不懂回 None。"""
    m = re.fullmatch(r"\s*(?:(\d+):)?(\d+(?:[.,]\d*)?)\s*[^\d\s]*\s*", text or "")
    if m is None:
        return None
    sec = float(m.group(2).replace(",", ".")) + (int(m.group(1)) * 60 if m.group(1) else 0)
    return sec if sec > 0 else None


def sign_icon(plus, color, size):
    """縮放列的 − ＋：自己畫（字型裡的減號不一定有、粗細也不一）。"""
    dpr = 2
    pm = QPixmap(size * dpr, size * dpr)
    pm.setDevicePixelRatio(dpr)
    pm.fill(Qt.GlobalColor.transparent)
    p = QPainter(pm)
    p.setRenderHint(QPainter.RenderHint.Antialiasing)
    p.setPen(QPen(color, 1.6, Qt.PenStyle.SolidLine, Qt.PenCapStyle.RoundCap))
    m = size * 0.25
    p.drawLine(QPointF(m, size / 2), QPointF(size - m, size / 2))
    if plus:
        p.drawLine(QPointF(size / 2, m), QPointF(size / 2, size - m))
    p.end()
    return QIcon(pm)


class ZoomBar(QFrame):
    """時間軸右上角常駐的縮放列（studio-ergonomics §1）：[−] 刻度 [+]｜整首、選取｜跟隨 ▾｜顯示範圍。

    按鈕不拿焦點（Ctrl+= 等照舊作用在時間軸）；顯示範圍可以點進去打秒數，Enter 套用、Esc 還原。
    右鍵開「檢視 ▸ 時間軸」選單。
    """

    def __init__(self, timeline):
        super().__init__(timeline.view)
        self.tl = timeline
        self.setObjectName("timeline.zoomBar")
        self.setAutoFillBackground(True)
        self.setBackgroundRole(QPalette.ColorRole.Window)
        self.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.customContextMenuRequested.connect(self._context_menu)
        row = QHBoxLayout(self)
        row.setContentsMargins(4, 0, 2, 0)
        row.setSpacing(2)

        def button(name, tip, fn, text=""):
            b = QToolButton(self)
            b.setObjectName(name)
            b.setAutoRaise(True)
            b.setFocusPolicy(Qt.FocusPolicy.NoFocus)
            b.setToolTip(tip)
            if text:
                b.setText(text)
            if fn is not None:
                b.clicked.connect(fn)
            row.addWidget(b)
            return b

        self.out_button = button("timeline.zoomOut", translate("Timeline", "縮小（Ctrl＋滾輪往下）"), lambda: timeline.zoom(1 / ZOOM_STEP))
        self.slider = QSlider(Qt.Orientation.Horizontal, self)
        self.slider.setObjectName("timeline.zoomSlider")
        self.slider.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.slider.setRange(0, SLIDER_STEPS)
        self.slider.setToolTip(translate("Timeline", "時間刻度（往右放大）"))
        self.slider.setFixedWidth(self.fontMetrics().horizontalAdvance("0") * 12)
        self.slider.valueChanged.connect(self._slid)
        row.addWidget(self.slider)
        self.in_button = button("timeline.zoomIn", translate("Timeline", "放大（Ctrl＋滾輪往上）"), lambda: timeline.zoom(ZOOM_STEP))
        self.fit_button = button("timeline.zoomFit", translate("Timeline", "整首符合視窗"), timeline.fit, translate("Timeline", "整首"))
        self.sel_button = button(
            "timeline.zoomSelectionButton", translate("Timeline", "放大至選取範圍"), timeline.zoom_selection, translate("Timeline", "選取")
        )
        self.follow_button = button("timeline.followButton", translate("Timeline", "跟隨播放頭"), None)
        self.follow_button.setPopupMode(QToolButton.ToolButtonPopupMode.InstantPopup)
        follow_menu = QMenu(self.follow_button)
        for mode in FOLLOW_MODES:
            follow_menu.addAction(timeline.reg.action(f"view.timeline.follow.{mode}"))
        self.follow_button.setMenu(follow_menu)
        self.range_edit = QLineEdit(self)
        self.range_edit.setObjectName("timeline.zoomRange")
        self.range_edit.setFocusPolicy(Qt.FocusPolicy.ClickFocus)
        self.range_edit.setAlignment(Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignVCenter)
        self.range_edit.setToolTip(translate("Timeline", "畫面顯示幾秒；可以直接打秒數（例：3.5 或 1:30）"))
        self.range_edit.setFixedWidth(self.fontMetrics().horizontalAdvance("000.0 秒") + 12)
        self.range_edit.editingFinished.connect(self._typed)
        self.range_edit.installEventFilter(self)
        row.addWidget(self.range_edit)
        self._syncing = False
        self.refresh_icons()

    def refresh_icons(self):
        size = max(10, self.fontMetrics().height() - 4)
        color = self.palette().color(QPalette.ColorRole.ButtonText)
        self.out_button.setIcon(sign_icon(False, color, size))
        self.in_button.setIcon(sign_icon(True, color, size))

    def changeEvent(self, e):
        super().changeEvent(e)
        # 換深淺色：加減號是畫成圖示的，照新的顏色重畫（建好之前也會收到）
        if e.type() in (QEvent.Type.PaletteChange, QEvent.Type.StyleChange) and hasattr(self, "in_button"):
            self.refresh_icons()

    def _context_menu(self, pos):
        sub = getattr(self.tl.win, "menus", {}).get("menu.view.timeline")
        if sub is not None:
            sub.exec(self.mapToGlobal(pos))

    def eventFilter(self, obj, e):
        if obj is self.range_edit and e.type() == QEvent.Type.KeyPress and e.key() == Qt.Key.Key_Escape:
            self.range_edit.clearFocus()
            self.sync()
            self.tl.view.setFocus(Qt.FocusReason.OtherFocusReason)
            return True
        return super().eventFilter(obj, e)

    def sync(self):
        """照時間軸目前的縮放更新刻度、顯示範圍與跟隨的文字。"""
        tl = self.tl
        lo, hi = tl.mpp_range()
        self._syncing = True
        if hi > lo:
            v = (math.log(hi) - math.log(max(lo, min(hi, tl.mpp)))) / (math.log(hi) - math.log(lo)) * SLIDER_STEPS
            self.slider.setValue(round(v))
        else:
            self.slider.setValue(0)
        self._syncing = False
        if not self.range_edit.hasFocus():
            self.range_edit.setText(range_text(tl.view.view_ms()))
        names = {"page": translate("Timeline", "翻頁"), "center": translate("Timeline", "置中"), "off": translate("Timeline", "不跟隨")}
        self.follow_button.setText(translate("Timeline", "跟隨：{0}").format(names[tl.follow_mode]))
        self.in_button.setEnabled(tl.mpp > lo * 1.001)
        self.out_button.setEnabled(tl.mpp < hi * 0.999)
        if self.width() != self.sizeHint().width():
            tl.place_zoom_bar()

    def _slid(self, v):
        if self._syncing:
            return
        lo, hi = self.tl.mpp_range()
        if hi <= lo:
            return
        self.tl.set_mpp(math.exp(math.log(hi) - v / SLIDER_STEPS * (math.log(hi) - math.log(lo))))

    def _typed(self):
        if not self.range_edit.hasFocus():
            return
        sec = parse_range(self.range_edit.text())
        if sec is not None:
            self.tl.set_mpp(sec * 1000.0 / max(1.0, self.tl.view.width() - self.tl.view.metrics()["label"]))
        self.range_edit.clearFocus()
        self.sync()
        self.tl.view.setFocus(Qt.FocusReason.OtherFocusReason)


class ZoomToast(QLabel):
    """縮放時在游標旁浮出的顯示範圍（studio-ergonomics §1）：停 0.8 秒後淡出；不拿焦點、滑鼠穿過去。"""

    def __init__(self, view):
        super().__init__(view)
        self.view = view
        self.setObjectName("timeline.zoomToast")
        self.setAutoFillBackground(True)
        self.setBackgroundRole(QPalette.ColorRole.ToolTipBase)
        self.setForegroundRole(QPalette.ColorRole.ToolTipText)
        self.setFrameShape(QFrame.Shape.StyledPanel)
        self.setMargin(4)
        self.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents)
        self.effect = QGraphicsOpacityEffect(self)
        self.setGraphicsEffect(self.effect)
        self.fade = QPropertyAnimation(self.effect, b"opacity", self)
        self.fade.setDuration(TOAST_FADE_MS)
        self.fade.setStartValue(1.0)
        self.fade.setEndValue(0.0)
        self.fade.setEasingCurve(QEasingCurve.Type.OutQuad)
        self.fade.finished.connect(self.hide)
        self.timer = QTimer(self)
        self.timer.setSingleShot(True)
        self.timer.setInterval(TOAST_MS)
        self.timer.timeout.connect(self.fade.start)
        self.hide()

    def show_at(self, text, x):
        self.fade.stop()
        self.effect.setOpacity(1.0)
        self.setText(text)
        self.adjustSize()
        m = self.view.metrics()
        left = m["label"] + 2
        nx = int(max(left, min(self.view.width() - self.width() - 2, x - self.width() / 2)))
        ny = int(m["ruler"] + max(0, (m["wave"] - self.height()) / 2))
        self.move(nx, ny)
        self.show()
        self.raise_()
        self.timer.start()


def make_dock(win, timeline):
    """時間軸的停靠面板：下方、橫跨全寬（studio-ui §1.4：左下、右下兩角歸給下方停靠區）。"""
    dock = QDockWidget(translate("Timeline", "時間軸"), win)
    dock.setObjectName("dock.timeline")
    dock.setWidget(timeline)
    win.setCorner(Qt.Corner.BottomLeftCorner, Qt.DockWidgetArea.BottomDockWidgetArea)
    win.setCorner(Qt.Corner.BottomRightCorner, Qt.DockWidgetArea.BottomDockWidgetArea)
    win.addDockWidget(Qt.DockWidgetArea.BottomDockWidgetArea, dock)
    return dock
