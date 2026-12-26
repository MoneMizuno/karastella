"""快速打點（全螢幕；docs/design/quick-tap.md §1、§2.1）：只做打點的全畫面——大字、大按鈕、一首從頭打到尾。

- 另一個全螢幕視窗，和編輯器同一份文件、同一套打點規則：這一頁也是打點面（`Tapping.add_page`），打點鍵、方向鍵、打點對象照
  打點模式；其餘用得到的快捷鍵把編輯器的 QAction 加進這個視窗（`KEYS`）。
- 歌詞帶哪些列、排在哪裡、停在哪裡由核心的畫面邏輯層算（`Session.quick_band`，和 Rust 版、平板同一份），這裡只畫看得到的幾列。
- 按鈕上寫的按鍵：最後一次用鍵盤就寫鍵盤的，用手把就寫手把的（`gamepad.Gamepad`）；改過快捷鍵、按鍵時照改過的。
"""

from pathlib import Path

import karastella
from karastella_qt.i18n import translate
from karastella_qt.texts import time_text
from PySide6.QtCore import QEvent, QObject, QRectF, QSize, Qt, QTimer, Signal
from PySide6.QtGui import QFont, QFontMetricsF, QGuiApplication, QIcon, QKeySequence, QPainter, QPainterPath, QPalette, QPen, QTransform
from PySide6.QtWidgets import QApplication, QHBoxLayout, QLabel, QPushButton, QSizePolicy, QStyle, QStyleOptionButton, QStylePainter, QVBoxLayout, QWidget

from karastella_studio import context_menus
from karastella_studio import tapping as tap_module
from karastella_studio.tappad import StampArea
from karastella_studio.transport import seek_step, speed_text

ACTION = "tag.quickTap"
# 除了打點面的按鍵，這一頁也用得到的指令（其他的在這裡不作用，免得在看不見的編輯器上開東西）
KEYS = (
    "file.save",
    "edit.undo",
    "edit.redo",
    "play.toggle",
    "play.volume.up",
    "play.volume.down",
    "play.volume.mute",
    "play.calibrate",
    "tag.tapMode",
    ACTION,
    "tag.firstLine",
    "tag.lastLine",
    "tag.nudge.plus50",
    "tag.nudge.minus50",
    "tag.nudge.plus100",
    "tag.nudge.minus100",
    "tag.nudge.plus10",
    "tag.nudge.minus10",
    "tag.nudge.plus1",
    "tag.nudge.minus1",
)
TARGETS = ("line", "word", "reading", "kana")
# 速度按鈕輪替的幾檔（和平板相同）
SPEEDS = (1.0, 0.75, 0.5)
# 拖多遠算左右滑（邏輯像素），多遠以內算點一下
SWIPE, SLOP = 80, 6
# 滾輪一格捲多少（邏輯像素）
WHEEL = 60
# 這一頁的字比一般的介面大多少；兩塊打點區的字
TEXT, PAD_TEXT = 1.25, 1.65


def _poly(path, *pts):
    path.moveTo(*pts[0])
    for q in pts[1:]:
        path.lineTo(*q)


def glyph(p, name, box, color):
    """按鈕上的圖示：自己畫（字型裡的符號不一定有、粗細也不一）。形狀照 16×16 的格子，和 Rust 版的 KGlyph 相同。"""
    fill, lines = QPainterPath(), QPainterPath()
    if name == "play":
        _poly(fill, (4, 2), (14, 8), (4, 14), (4, 2))
    elif name == "pause":
        fill.addRect(3, 2, 3.5, 12)
        fill.addRect(9.5, 2, 3.5, 12)
    elif name == "home":
        fill.addRect(2, 2, 2.5, 12)
        _poly(fill, (14, 2), (5.5, 8), (14, 14), (14, 2))
    elif name == "next":
        fill.addRect(11.5, 2, 2.5, 12)
        _poly(fill, (2, 2), (10.5, 8), (2, 14), (2, 2))
    elif name == "back":
        _poly(lines, (10.5, 2), (4.5, 8), (10.5, 14))
    elif name == "undo":
        _poly(lines, (5.5, 2.5), (2, 6), (5.5, 9.5))
        _poly(lines, (2.5, 6), (10, 6))
        lines.arcTo(6, 6, 8, 8, 90, -180)
        lines.lineTo(6, 14)
    elif name == "redo":
        _poly(lines, (10.5, 2.5), (14, 6), (10.5, 9.5))
        _poly(lines, (13.5, 6), (6, 6))
        lines.arcTo(2, 6, 8, 8, 90, 180)
        lines.lineTo(10, 14)
    elif name == "enter":
        _poly(lines, (13.5, 2.5), (13.5, 9), (3, 9))
        _poly(lines, (6.5, 5.5), (3, 9), (6.5, 12.5))
    elif name == "loop":
        _poly(lines, (3, 9), (3, 6))
        lines.arcTo(3, 4, 4, 4, 180, -90)
        lines.lineTo(13, 4)
        _poly(lines, (11, 2), (13, 4), (11, 6))
        _poly(lines, (13, 7), (13, 10))
        lines.arcTo(9, 8, 4, 4, 0, -90)
        lines.lineTo(3, 12)
        _poly(lines, (5, 10), (3, 12), (5, 14))
    p.save()
    p.setRenderHint(QPainter.RenderHint.Antialiasing)
    p.setTransform(QTransform.fromTranslate(box.x(), box.y()).scale(box.width() / 16, box.height() / 16), True)
    p.fillPath(fill, color)
    p.strokePath(lines, QPen(color, 1.6, Qt.PenStyle.SolidLine, Qt.PenCapStyle.RoundCap, Qt.PenJoinStyle.RoundJoin))
    p.restore()


def faded(color, alpha):
    c = color.toRgb()
    c.setAlphaF(alpha)
    return c


def cap_size(font, text):
    """按鍵的小框多大。"""
    fm = QFontMetricsF(font)
    return QSize(int(max(fm.height() + 2, fm.horizontalAdvance(text) + 10) + 0.5), int(fm.height() + 4.5))


def paint_cap(p, box, text, color):
    """畫成按鍵的樣子：細框、小字（同 Rust 版的 KKeyCap）。"""
    p.save()
    p.setRenderHint(QPainter.RenderHint.Antialiasing)
    p.setPen(QPen(faded(color, 0.5), 1))
    p.setBrush(Qt.BrushStyle.NoBrush)
    p.drawRoundedRect(box.adjusted(0.5, 0.5, -0.5, -0.5), 4, 4)
    p.setPen(faded(color, 0.8))
    p.drawText(box, Qt.AlignmentFlag.AlignCenter, text)
    p.restore()


def scaled(font, by):
    f = QFont(font)
    f.setPointSizeF(f.pointSizeF() * by)
    return f


class KeyButton(QPushButton):
    """圖示、字、對應的按鍵排成一列的按鈕（按鈕本身照系統的樣子畫）。`primary`：整塊用醒目的顏色。不拿焦點，打點不會擱置。"""

    GAP, SIDE, GLYPH = 6, 14, 18

    def __init__(self, name, text="", icon="", primary=False, checkable=False, label=""):
        super().__init__()
        self.setObjectName(f"quickTap.{name}")
        self.glyph, self.hint, self.primary, self.label = icon, "", primary, label
        self.setCheckable(checkable)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.setSizePolicy(QSizePolicy.Policy.Fixed, QSizePolicy.Policy.Fixed)
        self.setFont(scaled(self.font(), TEXT))
        if label:
            self.setToolTip(label)
        self.show_as(text)

    def show_as(self, text=None, icon=None, hint=None):
        """換字、圖示、按鍵（沒給的不動）。"""
        if text is not None:
            self.setText(text)
        if icon is not None:
            self.glyph = icon
        if hint is not None:
            self.hint = hint
        self.setAccessibleName(self.label or self.text())
        self.updateGeometry()
        self.update()

    def _parts(self):
        """由左到右：（種類, 寬）。"""
        out = []
        if self.glyph:
            out.append(("glyph", self.GLYPH))
        if self.text():
            out.append(("text", QFontMetricsF(self.font()).horizontalAdvance(self.text()) + 1))
        if self.hint:
            out.append(("hint", cap_size(scaled(self.font(), 0.8), self.hint).width()))
        return out

    def _width(self, parts):
        return sum(w for _k, w in parts) + self.GAP * max(0, len(parts) - 1)

    def sizeHint(self):
        h = max(44, self.fontMetrics().height() + 20)
        return QSize(max(h + 8, int(self._width(self._parts()) + 2 * self.SIDE + 0.5)), h)

    def minimumSizeHint(self):
        return self.sizeHint()

    def paintEvent(self, _e):
        p = QStylePainter(self)
        pal = self.palette()
        accent = pal.color(QPalette.ColorRole.Highlight)
        # 開著的：淡淡的底加框（系統給開著的按鈕實心的底，字會看不清楚）
        on = self.isChecked()
        if self.primary:
            p.setRenderHint(QPainter.RenderHint.Antialiasing)
            p.setPen(Qt.PenStyle.NoPen)
            p.setBrush(accent.darker(112) if self.isDown() else accent.lighter(108) if self.underMouse() else accent)
            p.drawRoundedRect(QRectF(self.rect()).adjusted(1, 1, -1, -1), 5, 5)
            color = pal.color(QPalette.ColorRole.HighlightedText)
        else:
            o = QStyleOptionButton()
            self.initStyleOption(o)
            o.text, o.icon = "", QIcon()
            if on:
                o.state = (o.state & ~QStyle.StateFlag.State_On) | QStyle.StateFlag.State_Off
            p.drawControl(QStyle.ControlElement.CE_PushButton, o)
            color = pal.color(QPalette.ColorRole.ButtonText)
            if on:
                p.setRenderHint(QPainter.RenderHint.Antialiasing)
                p.setPen(QPen(pal.color(QPalette.ColorRole.Accent), 1.5))
                p.setBrush(faded(accent, 0.3))
                p.drawRoundedRect(QRectF(self.rect()).adjusted(2, 2, -2, -2), 4, 4)
        parts = self._parts()
        x = (self.width() - self._width(parts)) / 2
        for kind, w in parts:
            if kind == "glyph":
                glyph(p, self.glyph, QRectF(x, (self.height() - w) / 2, w, w), color)
            elif kind == "text":
                p.setFont(self.font())
                p.setPen(color)
                p.drawText(QRectF(x, 0, w, self.height()), Qt.AlignmentFlag.AlignCenter, self.text())
            else:
                f = scaled(self.font(), 0.8)
                p.setFont(f)
                h = cap_size(f, self.hint).height()
                paint_cap(p, QRectF(x, (self.height() - h) / 2, w, h), self.hint, color)
            x += w + self.GAP
        p.end()


class Pads(StampArea):
    """左右兩大塊打點區：字下面畫按鍵。"""

    def _font(self):
        return scaled(self.font(), PAD_TEXT)

    def _paint_pad(self, p, r, i, lit):
        texts, caps = self.texts, self.hints
        self.texts = self.hints = [""] * len(texts)
        try:
            super()._paint_pad(p, r, i, lit)
        finally:
            self.texts, self.hints = texts, caps
        # 字與按鍵的小框當成一組，放在正中間
        color = self.palette().color(QPalette.ColorRole.Text)
        big, small = self._font(), scaled(self.font(), 1.6)
        h = QFontMetricsF(big).height()
        s = cap_size(small, caps[i]) if caps[i] else QSize(0, 0)
        gap = 4 if caps[i] else 0
        top = r.center().y() - (h + gap + s.height()) / 2
        p.setFont(big)
        p.setPen(color)
        p.drawText(QRectF(r.x(), top, r.width(), h), Qt.AlignmentFlag.AlignCenter, texts[i])
        if caps[i]:
            p.setFont(small)
            paint_cap(p, QRectF(r.center().x() - s.width() / 2, top + h + gap, s.width(), s.height()), caps[i], color)


class Band(QWidget):
    """歌詞帶：目前這一行放大、加框，蓋過的字變色、下面寫時間；前面的行淡、下一行中字、再下面小字。"""

    # 點了第幾行（`Session.quick_line` 的索引）第幾個單位；點了沒有字的地方；左右滑（往右＝前進）
    unitClicked = Signal(int, int)
    blankClicked = Signal()
    swiped = Signal(bool)

    def __init__(self, page):
        super().__init__(page)
        self.page = page
        self.setObjectName("quickTap.band")
        self.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Expanding)
        self.setMinimumHeight(180)
        self.setAccessibleName(translate("QuickTap", "歌詞"))
        # 捲開多遠（往下看是負的）；蓋一下、移動游標就回到目前這一行
        self.scroll = 0.0
        self.data = None
        self.hits = []
        self._press = None

    def follow(self):
        self.scroll = 0.0
        self.update()

    def _fonts(self, k):
        """各種字（邏輯像素）：行號、目前這一行、讀音、字下面的時間、行後面的時間；1～3 是其他行（照種類）。"""
        words = self.page.lyric_font()

        def f(base, px):
            x = QFont(base)
            x.setPixelSize(max(1, round(px * k)))
            return x

        return {
            "no": f(self.font(), 15),
            "big": f(words, 44),
            "ruby": f(words, 20),
            "time": f(self.font(), 14),
            "rest": f(self.font(), 15),
            1: f(words, 30),
            2: f(words, 22),
            3: f(words, 22),
        }

    def paintEvent(self, _e):
        s = self.page.session()
        if s is None:
            return
        d = self.data = s.quick_band(float(self.width()), float(self.height()), float(self.page.height()), self.scroll)
        lo, hi = d["scroll"]
        self.scroll = min(max(self.scroll, lo), hi)
        pal = self.palette()
        # 強調色的角色在深色時比 Highlight 亮，直接寫成字也看得清楚
        text, accent = pal.color(QPalette.ColorRole.WindowText), pal.color(QPalette.ColorRole.Accent)
        k, margin = d["scale"], d["margin"]
        width = self.width() - 2 * margin
        fonts = self._fonts(k)
        middle = Qt.AlignmentFlag.AlignVCenter | Qt.AlignmentFlag.AlignLeft
        self.hits = []
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        y, h = d["frame"]
        if h > 0:
            p.setPen(QPen(accent, 2))
            p.setBrush(faded(accent, 0.08))
            p.drawRoundedRect(QRectF(margin, y, width, h).adjusted(1, 1, -1, -1), 12, 12)
        for row in d["rows"]:
            kind, y, h, line, first, no = row[:6]
            x = margin + 20 * k
            if no:
                p.setFont(fonts["no"])
                p.setPen(faded(text, 0.7 if kind < 2 else 0.45))
                p.drawText(QRectF(x, y, 40 * k, h), middle, str(no))
            x += 38 * k
            if kind == 0:
                self._current(p, row, x, k, fonts, text, accent)
                continue
            start, units = row[10], row[11]
            fm = QFontMetricsF(fonts[kind])
            room = margin + width - x
            words = fm.elidedText("".join(u[0] for u in units), Qt.TextElideMode.ElideRight, room)
            p.setFont(fonts[kind])
            p.setPen(faded(text, {1: 1.0, 2: 0.45, 3: 0.6}[kind]))
            p.drawText(QRectF(x, y, room, h), middle, words)
            if start:
                at = x + fm.horizontalAdvance(words) + 6 * k
                p.setFont(fonts["rest"])
                p.setPen(faded(text, 0.45))
                p.drawText(QRectF(at, y, max(0.0, margin + width - at), h), middle, start)
            self.hits.append((QRectF(margin, y, width, h), line, first))
        p.end()

    def _current(self, p, row, x, k, fonts, text, accent):
        """目前這一行的一列：行頭的站、各單位（讀音、字、時間）、行尾的站。"""
        _kind, y, h, line, first, _no, last, head, end, end_timed, _start, units = row
        center = Qt.AlignmentFlag.AlignCenter
        quiet = faded(text, 0.45)
        big, small = QFontMetricsF(fonts["big"]), QFontMetricsF(fonts["ruby"])
        if head:
            p.setPen(Qt.PenStyle.NoPen)
            p.setBrush(accent)
            p.drawRoundedRect(QRectF(x, y + 26 * k, 8 * k, 66 * k), 3, 3)
        x += 14 * k
        for i, (word, timed, cursor, time, ruby) in enumerate(units):
            wide = [small.horizontalAdvance(r[0]) + 4 for r in ruby]
            over = sum(wide) + max(0, len(wide) - 1)
            w = max(64 * k, big.horizontalAdvance(word) + 20 * k, over + 8 * k)
            box = QRectF(x, y, w, h)
            if cursor:
                p.setPen(QPen(accent, 3))
                p.setBrush(faded(accent, 0.2))
                p.drawRoundedRect(box.adjusted(1.5, 1.5, -1.5, -1.5), 8, 8)
            at = x + (w - over) / 2
            p.setFont(fonts["ruby"])
            for (reading, r_timed, r_cursor), rw in zip(ruby, wide, strict=True):
                r = QRectF(at, y + 6 * k, rw, 26 * k)
                if r_cursor:
                    p.setPen(QPen(accent, 2))
                    p.setBrush(Qt.BrushStyle.NoBrush)
                    p.drawRoundedRect(r.adjusted(1, 1, -1, -1), 3, 3)
                p.setPen(accent if r_timed else text)
                p.drawText(r, center, reading)
                at += rw + 1
            p.setPen(accent if timed else text)
            p.setFont(fonts["big"])
            p.drawText(QRectF(x, y + 32 * k, w, 58 * k), center, word)
            p.setPen(accent if timed else quiet)
            p.setFont(fonts["time"])
            p.drawText(QRectF(x, y + 90 * k, w, 20 * k), center, time or "—")
            self.hits.append((box, line, first + i))
            x += w + 6 * k
        if last:
            r = QRectF(x, y + 26 * k, 22 * k, 66 * k)
            if end:
                p.setPen(QPen(accent, 3))
                p.setBrush(Qt.BrushStyle.NoBrush)
                p.drawRoundedRect(r.adjusted(1.5, 1.5, -1.5, -1.5), 4, 4)
            g = 16 * k
            glyph(p, "enter", QRectF(r.center().x() - g / 2, r.center().y() - g / 2, g, g), accent if end_timed else quiet)

    # ------------------------------------------------------------------ 滑鼠與觸控

    def wheelEvent(self, e):
        self.scroll += e.angleDelta().y() / 120 * WHEEL
        self.update()

    def mousePressEvent(self, e):
        if e.button() == Qt.MouseButton.LeftButton:
            # （按下的位置, 那時捲到哪裡, 有沒有拖開）
            self._press = (e.position(), self.scroll, False)

    # 連著點很快時第二下會變成「連按兩下」：一樣算點一下
    def mouseDoubleClickEvent(self, e):
        self.mousePressEvent(e)

    def mouseMoveEvent(self, e):
        if self._press is None:
            return
        at, scroll, moved = self._press
        d = e.position() - at
        if moved or max(abs(d.x()), abs(d.y())) > SLOP:
            self._press = (at, scroll, True)
            if abs(d.y()) >= abs(d.x()):
                self.scroll = scroll + d.y()
                self.update()

    def mouseReleaseEvent(self, e):
        if e.button() != Qt.MouseButton.LeftButton or self._press is None:
            return
        at, _scroll, moved = self._press
        self._press = None
        d = e.position() - at
        if moved:
            if abs(d.x()) > SWIPE and abs(d.x()) > 2 * abs(d.y()):
                self.swiped.emit(d.x() > 0)
            return
        hit = next(((line, unit) for r, line, unit in self.hits if r.contains(e.position())), None)
        if hit is None:
            self.blankClicked.emit()
        else:
            self.unitClicked.emit(*hit)


class QuickPage(QWidget):
    """整個畫面：頂列（結束、曲名、打點對象、時間、速度、存檔）、歌詞帶、說明、兩塊打點區、控制列。"""

    def __init__(self, quick):
        super().__init__(quick.win, Qt.WindowType.Window)
        self.quick = quick
        self.setObjectName("quickTap")
        self.setWindowTitle(translate("QuickTap", "快速打點"))
        self.setAccessibleName(translate("QuickTap", "快速打點"))
        self.setFocusPolicy(Qt.FocusPolicy.StrongFocus)
        self.setAttribute(Qt.WidgetAttribute.WA_InputMethodEnabled, False)
        self.end = KeyButton("end", translate("QuickTap", "結束"), "back")
        self.title = self._label("title")
        f = scaled(self.title.font(), TEXT)
        self.title.setFont(f)
        f.setBold(True)
        self.clock = self._label("clock")
        self.clock.setFont(self.title.font())
        self.title.setFont(f)
        names = (translate("QuickTap", "行頭"), translate("QuickTap", "逐字"), translate("QuickTap", "讀音"), translate("QuickTap", "假名"))
        self.targets = [KeyButton(f"target.{x}", name, checkable=True) for x, name in zip(TARGETS, names, strict=True)]
        self.speed = KeyButton("speed", checkable=True)
        self.save = KeyButton("save", translate("QuickTap", "存檔"))
        self.band = Band(self)
        self.status = self._label("status")
        self.status.setFont(scaled(self.status.font(), TEXT))
        self.status.setWordWrap(True)
        self.status.setMinimumHeight(self.status.fontMetrics().height() + 8)
        self.pads = Pads(quick.press, [translate("Tapping", "打點（左手）"), translate("Tapping", "打點（右手）")])
        self.pads.setObjectName("quickTap.pads")
        self.undo = KeyButton("undo", translate("QuickTap", "復原"), "undo")
        self.redo = KeyButton("redo", icon="redo", label=translate("QuickTap", "重做"))
        self.again = KeyButton("restartLine", translate("QuickTap", "這一行重來"))
        self.prev = KeyButton("prevLine", translate("QuickTap", "上一行"), "home")
        self.rewind = KeyButton("back")
        self.play = KeyButton("play", primary=True)
        self.forward = KeyButton("forward")
        self.next = KeyButton("nextLine", translate("QuickTap", "下一行"), "next")
        self.loop = KeyButton("loop", translate("QuickTap", "循環這一行"), "loop", checkable=True)
        self.calibrate = KeyButton("calibrate", translate("QuickTap", "校正"))

        # 左右兩半一樣寬，打點對象才在正中間
        top, row = self._bar(6)
        left = QHBoxLayout()
        left.addWidget(self.end)
        left.addWidget(self.title, 1)
        row.addLayout(left, 1)
        for b in self.targets:
            row.addWidget(b)
        right = QHBoxLayout()
        right.addStretch(1)
        for w in (self.clock, self.speed, self.save):
            right.addWidget(w)
        row.addLayout(right, 1)
        bottom, row = self._bar(12)
        row.addStretch(1)
        for b in (self.undo, self.redo, self.again, self.prev, self.rewind, self.play, self.forward, self.next, self.loop, self.calibrate):
            row.addWidget(b)
        row.addStretch(1)
        middle = QVBoxLayout()
        middle.setContentsMargins(18, 0, 18, 18)
        middle.setSpacing(8)
        middle.addWidget(self.status)
        middle.addWidget(self.pads)
        col = QVBoxLayout(self)
        col.setContentsMargins(0, 0, 0, 0)
        col.setSpacing(0)
        col.addWidget(top)
        col.addWidget(self.band, 1)
        col.addLayout(middle)
        col.addWidget(bottom)

    def _label(self, name):
        w = QLabel()
        w.setObjectName(f"quickTap.{name}")
        w.setTextFormat(Qt.TextFormat.PlainText)
        return w

    def _bar(self, pad):
        """頂列、控制列：底色和歌詞帶分開。"""
        w = QWidget(self)
        w.setAutoFillBackground(True)
        w.setBackgroundRole(QPalette.ColorRole.AlternateBase)
        row = QHBoxLayout(w)
        row.setContentsMargins(12, pad, 12, pad)
        row.setSpacing(8)
        return w, row

    def session(self):
        return self.quick.doc.session

    def lyric_font(self):
        """歌詞用歌詞表的字型（選項「編輯」頁；各語言的字形照它）。"""
        return self.quick.doc.table.font()

    def resizeEvent(self, e):
        super().resizeEvent(e)
        # 打點區約佔畫面高的四分之一（和平板同一個比例）
        self.pads.setFixedHeight(max(110, round(self.height() * 0.28) - 36))


class QuickTap(QObject):
    """進入、結束、把按鈕接到現有的指令、寫按鍵。"""

    def __init__(self, win, registry, document, tapping, transport, gamepad=None):
        super().__init__(win)
        self.win = win
        self.reg = registry
        self.doc = document
        self.tapping = tapping
        self.transport = transport
        self.gamepad = gamepad
        self.page = None
        self.active = False
        # 進入之前打點模式是不是本來就開著
        self._was_tapping = False
        self.action = registry.action(ACTION)
        self.action.triggered.connect(self.toggle)
        tb = transport.toolbar
        tb.insertAction(tapping.track_action, self.action)
        transport._no_click_focus(tb, self.action)
        tapping.stateChanged.connect(self._state)
        QGuiApplication.instance().focusWindowChanged.connect(self._window_changed)
        self.refresh_tips()

    def refresh_tips(self):
        """工具列的字、提示與這一頁的按鍵（改了快捷鍵、步距之後也叫一次）。"""
        self.transport.set_tip(ACTION, translate("QuickTap", "快速打點"))
        self._hints()

    # ------------------------------------------------------------------ 進出

    def toggle(self):
        if self.active:
            self.exit()
        else:
            self.enter()

    def enter(self):
        t = self.tapping
        self._was_tapping = t.active
        if not t.active:
            t.enter_mode()
        if not t.active:
            # 沒有音訊、沒有可以打的行：狀態列已經說明
            return
        if self.page is None:
            self._build()
        self.active = True
        page = self.page
        self._hints()
        self._play_state()
        self.refresh()
        self.show_page()
        page.activateWindow()
        page.setFocus(Qt.FocusReason.OtherFocusReason)

    def show_page(self):
        """開在編輯器那個螢幕，蓋住整個螢幕（測試換成一般的視窗）。"""
        self.page.setGeometry(self.win.screen().geometry())
        self.page.showFullScreen()

    def exit(self):
        if not self.active:
            return
        self.active = False
        self.win.activateWindow()
        self.doc.table.setFocus(Qt.FocusReason.OtherFocusReason)
        self.page.hide()
        if not self._was_tapping:
            self.tapping.exit_mode()

    def _build(self):
        page = self.page = QuickPage(self)
        t, trig = self.tapping, lambda cid: self.reg.action(cid).trigger
        # 樁是另一種模式，這一頁沒有
        t.add_page(page, TARGETS)
        self.transport.add_surface(page)
        for cid in KEYS:
            page.addAction(self.reg.action(cid))
        page.installEventFilter(self)
        # 整個畫面同一份右鍵選單（按鈕、打點區、歌詞帶上按都一樣；Menu 鍵、Shift+F10 也是）
        page.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        page.customContextMenuRequested.connect(lambda pos: self.build_context_menu().exec(page.mapToGlobal(pos)))
        page.end.clicked.connect(self.exit)
        for b, name in zip(page.targets, TARGETS, strict=True):
            b.clicked.connect(lambda _c=False, n=name: self._target(n))
        page.speed.clicked.connect(self._cycle_speed)
        for b, cid in ((page.save, "file.save"), (page.undo, "edit.undo"), (page.redo, "edit.redo")):
            b.clicked.connect(trig(cid))
        page.calibrate.clicked.connect(self._calibrate)
        page.loop.clicked.connect(self._loop)
        page.prev.clicked.connect(lambda: t.move("up"))
        page.next.clicked.connect(lambda: t.move("down"))
        page.rewind.clicked.connect(lambda: self._seek(-1))
        page.forward.clicked.connect(lambda: self._seek(1))
        page.play.clicked.connect(trig("play.toggle"))
        page.again.clicked.connect(self.restart_line)
        page.band.unitClicked.connect(self._unit)
        page.band.blankClicked.connect(trig("play.toggle"))
        page.band.swiped.connect(lambda on: self._seek(1 if on else -1))
        self.win.statusBar().messageChanged.connect(lambda _text: self._status())
        tr = self.transport
        tr.positionChanged.connect(self._clock)
        tr.playingChanged.connect(lambda _on: self._play_state())
        tr.audioChanged.connect(self._play_state)
        self.reg.action("play.loop.enable").toggled.connect(lambda _on: self._play_state())
        t.stationChanged.connect(self.refresh)
        if self.gamepad is not None:
            self.gamepad.usedChanged.connect(lambda _on: self._hints())
            self.gamepad.mapChanged.connect(self._hints)

    def _window_changed(self, window):
        """對話框（存檔、延遲校正…）關掉之後，系統把焦點還給它掛著的編輯器；開著時一律回到這一頁。"""
        if self.active and window is not None and window is self.win.windowHandle():
            QTimer.singleShot(0, self, self._take_back)

    def _take_back(self):
        if self.active and QApplication.activeModalWidget() is None and QApplication.activeWindow() is self.win:
            self.page.activateWindow()
            self.page.setFocus(Qt.FocusReason.OtherFocusReason)

    def eventFilter(self, obj, e):
        if obj is not self.page:
            return False
        if e.type() == QEvent.Type.KeyPress and e.key() == Qt.Key.Key_Escape and e.modifiers() == Qt.KeyboardModifier.NoModifier:
            self.exit()
            return True
        if e.type() == QEvent.Type.Close and self.active:
            # Alt+F4：回編輯器，不是關掉程式
            e.ignore()
            self.exit()
            return True
        return False

    def build_context_menu(self):
        return context_menus.build(self.win, context_menus.QUICK)

    def _state(self, state):
        if not self.active:
            return
        if state == tap_module.OFF:
            # 換了音檔、關了文件、按了打點模式的快捷鍵：打點模式已經關了，這一頁跟著收
            self._was_tapping = True
            self.exit()
        else:
            self.refresh()

    # ------------------------------------------------------------------ 動作

    def press(self):
        t = self.tapping
        if t.state == tap_module.SUSPENDED:
            self.page.setFocus(Qt.FocusReason.OtherFocusReason)
        t.stamp()

    def _target(self, name):
        self.tapping.set_target(name)
        self.refresh()

    def _seek(self, direction):
        tr = self.transport
        tr.step(direction * seek_step(Qt.KeyboardModifier.NoModifier, tr._seek_steps()))

    def _cycle_speed(self):
        tr = self.transport
        i = next((i for i, v in enumerate(SPEEDS) if abs(v - tr.rate) < 1e-6), -1)
        tr.set_speed(SPEEDS[(i + 1) % len(SPEEDS)])
        self._play_state()

    def _loop(self):
        """循環這一行；已經在循環時關掉。"""
        on = self.reg.action("play.loop.enable")
        if self.transport.loop_line is not None and on.isChecked():
            on.trigger()
        else:
            self.reg.action("play.loop.line").trigger()
        self._play_state()

    def _calibrate(self):
        """正在用手把時校正的是手把，否則是這個輸出裝置（鍵盤）。"""
        g = self.gamepad
        if g is not None and g.with_pad and g.first() is not None:
            from karastella_studio import calibration

            calibration.open_dialog(self.win, self.transport, g.settings, g)
        else:
            self.reg.action("play.calibrate").trigger()

    def _unit(self, index, unit):
        at = self.doc.session.quick_line(index)
        if at is not None:
            self.tapping.click(at[0], at[1], unit)
            self.refresh()

    def restart_line(self):
        """這一行重來：清掉這一行的時間（一步復原），游標回到第一個字。"""
        s, band = self.doc.session, self.page.band
        line = s.quick_band(float(band.width()), float(band.height()), float(self.page.height()), 0.0)["line"]
        at = s.quick_line(line) if line is not None else None
        if at is None:
            return
        try:
            cs, cleared = s.quick_restart_line(*at)
        except karastella.EditRefused:
            self.tapping.editing.sync_mark()
            return
        self.tapping.restarted(cs)
        if cleared:
            self.win.statusBar().showMessage(translate("QuickTap", "已清除這一行的時間（可復原）。"), 4000)
        self.refresh()

    # ------------------------------------------------------------------ 顯示

    def refresh(self):
        """游標、時間變了：歌詞帶回到目前這一行；打點對象、能不能打。"""
        if not self.active:
            return
        page, t = self.page, self.tapping
        page.band.follow()
        for b, name in zip(page.targets, TARGETS, strict=True):
            b.setChecked(name == t.target)
        page.pads.setEnabled(t.ready)
        s = self.doc.session
        audio = (s.audio() or {}).get("file_name") if s is not None else None
        name = audio or (s.path if s is not None else None)
        page.title.setText(Path(name).stem if name else translate("Export", "未命名"))
        self._status()

    def _status(self):
        """歌詞下面那一行：編輯器狀態列的訊息；沒有訊息時寫游標停在哪一站、有沒有時間。"""
        if not self.active:
            return
        text = self.win.statusBar().currentMessage()
        info = self.doc.session.tap_info() if not text and self.tapping.active else None
        if info is not None:
            where = self.tapping._where(info["at"])
            if info["existing"] is None:
                text = translate("QuickTap", "{0}：尚無時間").format(where)
            else:
                text = translate("QuickTap", "{0}：已有 {1}，再打一次會覆寫").format(where, time_text(info["existing"]))
        self.page.status.setText(text)

    def _clock(self, pos):
        if self.active and self.transport.data is not None:
            text = karastella.quick_clock(int(pos), int(self.transport.data.duration_ms))
            if text != self.page.clock.text():
                self.page.clock.setText(text)

    def _play_state(self):
        if self.page is None:
            return
        page, tr = self.page, self.transport
        page.play.show_as(translate("QuickTap", "暫停") if tr.playing else translate("QuickTap", "播放"), "pause" if tr.playing else "play")
        plain = abs(tr.rate - 1) < 1e-6
        page.speed.show_as("1.0×" if plain else speed_text(tr.rate))
        page.speed.setChecked(not plain)
        page.loop.setChecked(tr.loop_line is not None and self.reg.action("play.loop.enable").isChecked())
        if tr.player is not None:
            self._clock(tr.position_ms())

    def _hints(self):
        """按鈕上寫的按鍵。"""
        if self.page is None:
            return
        page, g, tr = self.page, self.gamepad, self.transport
        step = f"{seek_step(Qt.KeyboardModifier.NoModifier, tr._seek_steps()) / 1000:g}"
        page.rewind.show_as(translate("Transport", "−{0} 秒").format(step))
        page.forward.show_as(translate("Transport", "+{0} 秒").format(step))
        if g is not None and g.with_pad:
            pads = [g.hint("stamp", 0), g.hint("stamp", 1)]
            keys = (g.hint("exit"), g.speed_hint(), g.hint("undo"), "", g.hint("prev_line"), g.hint("next_line"), g.hint("seek_back"), g.hint("seek_forward"), g.hint("play_pause"), g.hint("loop_line"))
        else:

            def key(cid):
                k = tr.first_key(cid)
                return "" if k == "—" else k

            names = [QKeySequence(k).toString(QKeySequence.SequenceFormat.NativeText) for _sc, k in tap_module.TAP_KEYS] or [""]
            pads = [names[0], names[min(1, len(names) - 1)]]
            speed = " ".join(x for x in (key("play.speed.slower"), key("play.speed.faster")) if x)
            keys = ("Esc", speed, key("edit.undo"), key("edit.redo"), "↑", "↓", key("play.back"), key("play.forward"), "Space", key("play.loop.line"))
        buttons = (page.end, page.speed, page.undo, page.redo, page.prev, page.next, page.rewind, page.forward, page.play, page.loop)
        for b, k in zip(buttons, keys, strict=True):
            b.show_as(hint=k)
        page.pads.hints = pads
        page.pads.update()
