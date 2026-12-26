"""觸控打點鈕：視窗最下面的打點區（左右兩大塊），或控制列上的一顆大按鈕（design/tablet-adaptation §2；設定 `editor.tap_pad`）。

- 打點模式開著、而且「檢視 ▸ 面板 ▸ 打點區」打開時才出現。電腦上預設關（用鍵盤打）；改過就照你的（介面狀態 `tap_pad`）。
- **按下的瞬間就蓋章**（第一個動作是讀音訊時鐘），和打點鍵同一條路；按住不放只算一次，放開不再蓋。
- 兩手輪流快打時，前一指常常還沒離開：每一根手指按下各算一次。兩塊之間的縫也算（按到縫裡不會漏）。
- 按打點鈕不拿焦點，打點不會擱置；已經擱置時，先把焦點還給歌詞表再蓋。
- 沒有音訊、已經到最後一站時變淡，按了不作用。
"""

from karastella_qt.appearance import line_color
from karastella_qt.i18n import translate
from PySide6.QtCore import QEvent, QObject, QRectF, QSize, Qt, QTimer
from PySide6.QtGui import QEventPoint, QFontMetrics, QKeySequence, QPainter, QPalette, QPen
from PySide6.QtWidgets import QHBoxLayout, QLabel, QMenu, QSizePolicy, QToolBar, QToolButton, QVBoxLayout, QWidget

from karastella_studio.tapping import SUSPENDED, TAP_KEYS

# 打點區的高、控制列上那一顆的大小（邏輯像素；觸控目標至少 44，打點要更大）
PAD_HEIGHT = 112
BUTTON_SIZE = QSize(150, 40)
GAP = 12

TOUCH = (QEvent.Type.TouchBegin, QEvent.Type.TouchUpdate, QEvent.Type.TouchEnd, QEvent.Type.TouchCancel)


class StampArea(QWidget):
    """可以打的地方。`texts`：各塊上面的字（一塊或左右兩塊）；`hints`：下面的小字（鍵盤的打點鍵）。"""

    def __init__(self, on_stamp, texts, solid=False):
        super().__init__()
        self.texts = texts
        self.hints = [""] * len(texts)
        # 控制列上的那一顆：整塊用醒目的顏色，不會和旁邊的「打點模式」看錯
        self.solid = solid
        self._stamp = on_stamp
        # 按著的：手指的編號（滑鼠是 None）→ 在第幾塊
        self._held = {}
        self.setAttribute(Qt.WidgetAttribute.WA_AcceptTouchEvents)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.setAccessibleName(texts[0])
        self.setContextMenuPolicy(Qt.ContextMenuPolicy.DefaultContextMenu)

    def zone_at(self, x):
        return min(len(self.texts) - 1, max(0, int(x * len(self.texts) / max(1, self.width()))))

    def lit(self):
        """現在亮著的是哪幾塊。"""
        return set(self._held.values())

    def _hold(self, key, pos):
        self._held[key] = self.zone_at(pos.x())
        self.update()

    def _release(self, key):
        if self._held.pop(key, None) is not None:
            self.update()

    def event(self, e):
        if e.type() in TOUCH:
            self._touch(e)
            # 收下觸控事件：之後不會再補送成滑鼠（同一下不會蓋兩次）
            e.accept()
            return True
        return super().event(e)

    def _touch(self, e):
        if e.type() == QEvent.Type.TouchCancel:
            self._held.clear()
            self.update()
            return
        pressed = [p for p in e.points() if p.state() == QEventPoint.State.Pressed]
        for _p in pressed:
            # 第一個動作：蓋章
            self._stamp()
        for p in pressed:
            self._hold(p.id(), p.position())
        for p in e.points():
            if p.state() == QEventPoint.State.Released:
                self._release(p.id())

    def mousePressEvent(self, e):
        if e.button() != Qt.MouseButton.LeftButton:
            super().mousePressEvent(e)
            return
        self._stamp()
        self._hold(None, e.position())

    # 快打時第二下會變成「連按兩下」：一樣算一次
    def mouseDoubleClickEvent(self, e):
        self.mousePressEvent(e)

    def mouseReleaseEvent(self, e):
        if e.button() == Qt.MouseButton.LeftButton:
            self._release(None)

    def changeEvent(self, e):
        if e.type() == QEvent.Type.EnabledChange and not self.isEnabled():
            self._held.clear()
        super().changeEvent(e)
        self.update()

    # ------------------------------------------------------------------ 畫面

    def sizeHint(self):
        return BUTTON_SIZE if self.solid else QSize(480, PAD_HEIGHT)

    def minimumSizeHint(self):
        fm = QFontMetrics(self._font())
        need = sum(fm.horizontalAdvance(t) + 24 for t in self.texts)
        return QSize(max(need, BUTTON_SIZE.width()) if self.solid else need, BUTTON_SIZE.height() if self.solid else 64)

    def _font(self):
        f = self.font()
        if self.solid:
            f.setBold(True)
        else:
            f.setPointSizeF(f.pointSizeF() * 1.3)
        return f

    def paintEvent(self, _e):
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        n = len(self.texts)
        w = (self.width() - GAP * (n - 1)) / n
        lit = self.lit()
        if not self.isEnabled():
            p.setOpacity(0.4)
        for i in range(n):
            r = QRectF(i * (w + GAP), 0, w, self.height())
            if self.solid:
                self._paint_button(p, r, i in lit)
            else:
                self._paint_pad(p, r, i, i in lit)
        p.end()

    def _paint_button(self, p, r, lit):
        pal = self.palette()
        fill = pal.color(QPalette.ColorRole.Highlight)
        p.setPen(QPen(pal.color(QPalette.ColorRole.WindowText), 3) if lit else Qt.PenStyle.NoPen)
        p.setBrush(fill.lighter(140) if lit else fill)
        p.drawRoundedRect(r.adjusted(2, 2, -2, -2), 6, 6)
        p.setFont(self._font())
        p.setPen(pal.color(QPalette.ColorRole.HighlightedText))
        text = self.texts[0] + (f"　{self.hints[0]}" if self.hints[0] else "")
        p.drawText(r, Qt.AlignmentFlag.AlignCenter, text)

    def _paint_pad(self, p, r, i, lit):
        pal = self.palette()
        accent = pal.color(QPalette.ColorRole.Highlight)
        p.setPen(QPen(accent if lit else line_color(pal), 2))
        p.setBrush(pal.color(QPalette.ColorRole.Base))
        box = r.adjusted(1, 1, -1, -1)
        p.drawRoundedRect(box, 12, 12)
        if lit:
            tint = accent
            tint.setAlphaF(0.45)
            p.setBrush(tint)
            p.drawRoundedRect(box, 12, 12)
        p.setFont(self._font())
        p.setPen(pal.color(QPalette.ColorRole.Text))
        big = p.fontMetrics().height()
        small = QFontMetrics(self.font()).height() if self.hints[i] else 0
        top = r.center().y() - (big + small) / 2
        p.drawText(QRectF(r.x(), top, r.width(), big), Qt.AlignmentFlag.AlignCenter, self.texts[i])
        if self.hints[i]:
            p.setFont(self.font())
            p.setPen(pal.color(QPalette.ColorRole.PlaceholderText))
            p.drawText(QRectF(r.x(), top + big, r.width(), small), Qt.AlignmentFlag.AlignCenter, self.hints[i])


class TapPad(QObject):
    """打點鈕的出現與收起、兩種放法、右鍵選單（studio-ui §3.2 S26）。"""

    def __init__(self, win, registry, tapping, transport, settings=None):
        super().__init__(win)
        self.win = win
        self.reg = registry
        self.tapping = tapping
        self.settings = settings
        self.action = registry.action("view.panel.tapPad")
        # 改過就照你的；沒改過時電腦上是關的
        self.action.setChecked(self._ui_state().get("tap_pad") is True)
        self.place = self._placement()

        # 打點區：最下面的一條（跨整個視窗），標題列右邊可以收起
        self.pads = StampArea(self.press, [translate("Tapping", "打點（左手）"), translate("Tapping", "打點（右手）")])
        self.pads.setObjectName("tapPad.pads")
        self.fold = QToolButton()
        self.fold.setObjectName("tapPad.fold")
        self.fold.setAutoRaise(True)
        self.fold.setToolButtonStyle(Qt.ToolButtonStyle.ToolButtonTextBesideIcon)
        self.fold.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self.fold.clicked.connect(self._toggle_fold)
        self.folded = False
        title = QLabel(translate("Tapping", "打點區"))
        title.setObjectName("tapPad.title")
        head = QHBoxLayout()
        head.addWidget(title)
        head.addStretch(1)
        head.addWidget(self.fold)
        self.strip = QWidget()
        self.strip.setObjectName("tapPad.strip")
        self.strip.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Fixed)
        col = QVBoxLayout(self.strip)
        col.setContentsMargins(12, 4, 12, 8)
        col.setSpacing(4)
        col.addLayout(head)
        col.addWidget(self.pads)
        self.bar = QToolBar(translate("Tapping", "打點區"), win)
        self.bar.setObjectName("toolbar.tapPad")
        self.bar.setMovable(False)
        self.bar.addWidget(self.strip)
        # 開關只有「檢視 ▸ 面板 ▸ 打點區」這一個（Qt 自己的那一項不照打點模式走）
        self.bar.toggleViewAction().setVisible(False)
        win.addToolBar(Qt.ToolBarArea.BottomToolBarArea, self.bar)
        # 還原工作區會照存的時候顯示或藏起來：照現在的狀態改回來
        self.bar.visibilityChanged.connect(lambda _on: self._sync_later())

        # 打點鈕：控制列上、音量前面
        self.button = StampArea(self.press, [translate("Tapping", "打點")], solid=True)
        self.button.setObjectName("tapPad.button")
        self.button_action = transport.toolbar.insertWidget(transport.volume_action, self.button)
        for w in (self.pads, self.button, self.strip):
            w.contextMenuEvent = lambda e: self.build_context_menu().exec(e.globalPos())

        self.action.toggled.connect(self._toggled)
        tapping.stateChanged.connect(lambda _s: self.sync())
        tapping.stationChanged.connect(self.sync)
        self.refresh_hints()
        self._show_fold()
        self.sync()

    # ------------------------------------------------------------------ 打點

    def press(self):
        t = self.tapping
        if t.state == SUSPENDED:
            t.doc.table.setFocus(Qt.FocusReason.OtherFocusReason)
        t.stamp()

    # ------------------------------------------------------------------ 顯示

    def _placement(self):
        loaded = self.settings.load() if self.settings is not None else None
        return "toolbar" if loaded is not None and loaded.get("editor.tap_pad") == "toolbar" else "bottom"

    def reload_settings(self):
        """選項改了放的位置。"""
        self.place = self._placement()
        self.sync()

    def wanted(self):
        """現在該出現的是哪一種：`bottom`、`toolbar` 或 None。"""
        return self.place if self.tapping.active and self.action.isChecked() else None

    def sync(self):
        want = self.wanted()
        self.bar.setVisible(want == "bottom")
        self.button_action.setVisible(want == "toolbar")
        for w in (self.pads, self.button):
            w.setEnabled(self.tapping.ready)

    def _sync_later(self):
        if self.bar.isVisible() != (self.wanted() == "bottom") and self.win.isVisible():
            QTimer.singleShot(0, self, self.sync)

    def refresh_hints(self):
        """各塊下面寫鍵盤的打點鍵（改了快捷鍵之後也叫一次）；只設了一個鍵時兩塊都寫它。"""
        names = [QKeySequence(key).toString(QKeySequence.SequenceFormat.NativeText) for _sc, key in TAP_KEYS]
        hint = lambda i: translate("Tapping", "鍵盤 {0}").format(names[i] if i < len(names) else names[0]) if names else ""
        self.pads.hints = [hint(0), hint(1)]
        self.button.hints = ["／".join(names)]
        self.pads.update()
        self.button.update()

    def _toggle_fold(self):
        self.folded = not self.folded
        self._show_fold()

    def _show_fold(self):
        self.pads.setVisible(not self.folded)
        self.fold.setText(translate("Tapping", "展開") if self.folded else translate("Tapping", "收起"))
        self.fold.setArrowType(Qt.ArrowType.UpArrow if self.folded else Qt.ArrowType.DownArrow)

    def _toggled(self, on):
        if on and self.folded:
            self._toggle_fold()
        self.sync()
        if self.settings is None:
            return
        state = self._ui_state()
        state["tap_pad"] = bool(on)
        saved = self.settings.save_ui_state(state)
        if not saved.ok:
            self.win.statusBar().showMessage(translate("StatusBar", "設定未能儲存（{0}）。").format(saved.code), 5000)

    def _ui_state(self):
        if self.settings is None:
            return {}
        state, _kept, _diags = self.settings.ui_state()
        return dict(state) if isinstance(state, dict) else {}

    def build_context_menu(self):
        """右鍵（S26）：打點模式、打點對象、打點區的開關。"""
        menu = QMenu(self.win)
        menu.addAction(self.reg.action("tag.tapMode"))
        target = getattr(self.win, "menus", {}).get("menu.tag.target")
        if target is not None:
            menu.addMenu(target)
        menu.addSeparator()
        menu.addAction(self.action)
        return menu
