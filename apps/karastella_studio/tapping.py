"""打點模式（tap-flow §1、§2、§7；studio-ui §1.8）。

- 四種狀態：關閉、待命（開著但沒在播放）、打點中（開著而且在播放）、擱置中（焦點離開打點面）。
  待命與打點中**只由播放狀態的改變切換**（不管從哪裡開始或停止播放；tap-flow §1.3）。
- 打點面是歌詞表與時間軸。打點鍵是 F 與 J 的**實體鍵位**（Windows 看掃描碼，其他平台退回按鍵碼）：
  在打點面的事件過濾器裡，**第一個動作就呼叫核心的 `tap_stamp`**（綁定的入口先讀音訊時鐘），畫面更新排在之後。
- GC：進入打點中時 `gc.freeze; gc.disable`，不先回收；離開打點中（含停止後的寬限時間過完）才恢復並回收一次。
- 寬限時間＝這個輸出裝置的校正量（絕對值）＋300 ms（tap-flow §2.4）。停止後的寬限時間內遲到的按鍵照樣算這一遍；
  播放中跳轉（含循環目前行的繞回；倒退／前進與手動 A-B 繞回不移游標，PV-2）後，等聽到新位置再過寬限時間才移游標，這段時間內的按鍵照值的歸屬蓋（核心判斷）。
- 預捲：在打點模式用「播放／暫停」從待命開始播放時先往前退（`tap.preroll_s`，預設 2 秒；tap-flow §2.5）。
"""

import gc
import sys

import karastella
from karastella_qt import plain, usage
from karastella_qt.i18n import translate
from karastella_qt.texts import time_text
from PySide6.QtCore import QEvent, QObject, Qt, QTimer, Signal
from PySide6.QtGui import QKeySequence
from PySide6.QtWidgets import QApplication, QComboBox, QLabel, QMenu, QMenuBar

from karastella_studio.editing import refusal_text
from karastella_studio.lyrics_table import track_name

# 寬限時間：校正量的絕對值＋這麼多（tap-flow §2.4）
GRACE_EXTRA_MS = 300
# 打點鍵：（掃描碼, 按鍵）；預設 F、J（Windows 的 set 1 掃描碼；實體鍵位，不受鍵盤配置影響）。
# 「工具 ▸ 鍵盤快捷鍵…」可以改（shortcuts.set_tap_keys；settings §8.9 `tap_keys`）
TAP_KEYS = [(0x21, int(Qt.Key.Key_F)), (0x24, int(Qt.Key.Key_J))]


def set_tap_keys(keys):
    """換打點鍵：[(掃描碼（沒有時 0）, Qt 的按鍵)]。"""
    TAP_KEYS[:] = [(int(sc or 0), int(k)) for sc, k in keys]
# 打點模式中的方向鍵（暫定，PV-1；studio-ui §4.4）：←／→ 與 Ctrl＋方向鍵都移動打點游標（播放頭改用逗號、句點，
# 方向鍵只留給打點游標：PV-134）；沒列的（↑／↓、Alt＋方向鍵）照平常的指令
TAP_MODE_ARROWS = {
    (Qt.Key.Key_Left, False): "left",
    (Qt.Key.Key_Right, False): "right",
    (Qt.Key.Key_Left, True): "left",
    (Qt.Key.Key_Right, True): "right",
    (Qt.Key.Key_Up, True): "up",
    (Qt.Key.Key_Down, True): "down",
}
# 全螢幕的快速打點沒有歌詞表：不加修飾鍵的上下也是換行（歌詞表自己會處理）
PAGE_ARROWS = {Qt.Key.Key_Up: "up", Qt.Key.Key_Down: "down"}
OFF, STANDBY, LIVE, SUSPENDED = "off", "standby", "live", "suspended"
# 打點對象（1～5；順序同快捷鍵）
TARGETS = ("line", "word", "reading", "kana", "stake")


def is_tap_key(e):
    if e.modifiers() & ~Qt.KeyboardModifier.KeypadModifier & (Qt.KeyboardModifier.ControlModifier | Qt.KeyboardModifier.AltModifier | Qt.KeyboardModifier.MetaModifier | Qt.KeyboardModifier.ShiftModifier):
        return False
    return _tap_key_matches(e)


def is_split_tap_key(e):
    """Shift＋打點鍵：邊打點邊切（按鍵暫定，PV-136）。"""
    mods = e.modifiers() & ~Qt.KeyboardModifier.KeypadModifier
    if mods != Qt.KeyboardModifier.ShiftModifier:
        return False
    return _tap_key_matches(e)


def _tap_key_matches(e):
    sc = e.nativeScanCode() if sys.platform == "win32" else 0
    for k_sc, k_key in TAP_KEYS:
        # 有掃描碼時比實體鍵位；沒有（合成的按鍵、其他平台）時比按鍵
        if (sc and k_sc and sc == k_sc) or ((not sc or not k_sc) and e.key() == k_key):
            return True
    return False


def tap_mode_arrow(e):
    """打點模式裡改了意思的方向鍵：回傳指令 ID（倒退／前進）或游標方向；其他按鍵 None。"""
    mods = e.modifiers() & ~Qt.KeyboardModifier.KeypadModifier
    if mods not in (Qt.KeyboardModifier.NoModifier, Qt.KeyboardModifier.ControlModifier):
        return None
    return TAP_MODE_ARROWS.get((e.key(), mods == Qt.KeyboardModifier.ControlModifier))


def calibration_ms(settings, device_id):
    """`audio.calibration` 裡這個裝置的校正量（毫秒；通常為負）；沒有時 None。

    一筆是 {device, offset_ms, jitter_ms, keyboard, date}（延遲校正的對話框寫入）。
    """
    if settings is None or device_id is None:
        return None
    entries = settings.load().get("audio.calibration") or []
    for e in entries if isinstance(entries, list) else []:
        if isinstance(e, dict) and e.get("device") == device_id and isinstance(e.get("offset_ms"), (int, float)):
            return float(e["offset_ms"])
    return None


# 打點模式中停用的指令面單鍵
TAP_BLOCKED = (
    "tag.clear",
    "tag.setToPlayhead",
    "tag.setTime",
    "play.selection",
    "play.toSelection",
    "play.loop.selection",
    "lyric.insertLine.above",
    "lyric.insertLine.below",
    "lyric.splitLine",
    "lyric.joinLine",
    "lyric.seg.mergePrev",
    "lyric.reading.toggleDisplay",
)


class Tapping(QObject):
    # 蓋了一下：蓋下去的值（預覽跟著打點跳）
    stamped = Signal(float)
    # 離開打點中（寬限時間也過完、GC 恢復了）：延後的自動存檔這時才寫
    settled = Signal()
    # 狀態變了（off、standby、live、suspended）：預覽的「打點中」標示跟著
    stateChanged = Signal(str)
    # 停在哪一站變了（蓋了一下、移動、打點對象變了）：`ready` 跟著變
    stationChanged = Signal()
    # 打點貼上（②、PV-471）：打點中按特殊貼上的鍵，按下那一刻的有效時間（毫秒）
    pasteHeard = Signal(int)

    def __init__(self, win, document, registry, editing, transport, timeline, settings=None):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.transport = transport
        self.timeline = timeline
        self.settings = settings
        loaded = settings.load() if settings is not None else None
        self.preroll_s = float(loaded.get("tap.preroll_s", 2)) if loaded is not None else 2.0
        self.end_stop = bool(loaded.get("tap.word_line_end_stop", True)) if loaded is not None else True
        self.target = "line"
        self.state = OFF
        # 現在按打點鍵蓋得下去：有音訊、還沒到最後（觸控打點鈕照它變淡）
        self.ready = False
        # 狀態列上這次寫的「將覆寫」
        self._warned = ""
        self._frozen = False
        self._live_until = None
        self._pending = None
        # 校正量的快取：(裝置 id, 校正量)。蓋章前不讀設定檔（第一個動作就讀時鐘）
        self._cal = None
        # 量測用：設成 list 時，每次蓋章記（變更集回來、歌詞表與時間軸更新完、預覽也更新完）的時鐘奈秒
        self.probe = None
        # 預捲的基準：最後動的是播放頭還是游標（tap-flow §2.5 第 1 條）
        self._last_moved = "cursor"
        self.surfaces = [document.table, timeline.view]
        # 其中沒有歌詞表的（全螢幕的快速打點）
        self.pages = []
        self._grace = QTimer(self)
        self._grace.setSingleShot(True)
        self._grace.timeout.connect(self._grace_over)
        self._jump_timer = QTimer(self)
        self._jump_timer.setSingleShot(True)
        self._jump_timer.timeout.connect(self._jump_settled)
        self.label = QLabel()
        self.label.setObjectName("status.tap")
        self.label.setTextFormat(Qt.TextFormat.PlainText)
        win.statusBar().addPermanentWidget(self.label)

        reg = registry
        reg.action("tag.tapMode").triggered.connect(self.toggle_mode)
        # 「打點（蓋章）」只在打點模式中有作用：平常停用（不讓它看起來能按、按了沒有反應）
        stamp = reg.action("tag.stamp")
        stamp.triggered.connect(self.stamp)
        stamp.setEnabled(False)
        reg.action("tag.tapMode").toggled.connect(stamp.setEnabled)
        for target in TARGETS:
            reg.surface(f"tag.target.{target}", *self.surfaces).triggered.connect(lambda _=False, t=target: self.set_target(t))
        self._build_toolbar()
        for w in self.surfaces:
            w.installEventFilter(self)
        QApplication.instance().focusChanged.connect(self._focus_changed)
        transport.playingChanged.connect(self._playing_changed)
        transport.jumped.connect(self._jumped)
        transport.audioReplaced.connect(lambda: self.exit_mode())
        transport.preroll = self.preroll_start
        transport.grace_ms = self.grace_ms
        document.sessionChanged.connect(lambda: self.exit_mode())
        # 要換文件時先在舊文件上結束打點模式，「離開時列出來」照樣作用在剛打的那份
        document.leaving.append(lambda: self.exit_mode(list_now=True))
        # 讀音一份一站的設定：開檔就交給核心（歌詞表的提示與打點的站序一致）
        document.sessionChanged.connect(self._apply_whole_readings)
        editing.tapping = self
        self._show()

    def add_page(self, widget, targets):
        """多一個打點面（快速打點的全螢幕頁）：它有焦點時，打點鍵、方向鍵、`targets` 這幾個打點對象一樣作用。"""
        self.surfaces.append(widget)
        self.pages.append(widget)
        for target in targets:
            self.reg.surface(f"tag.target.{target}", widget)
        widget.installEventFilter(self)

    # ------------------------------------------------------------------ 傳輸列（studio-ui §1.5）

    def _build_toolbar(self):
        """傳輸列上的打點模式開關與打點對象：點了不取焦點，打點中點它們不會擱置；選了對象，焦點回到歌詞表。"""
        t = self.transport
        a = self.reg.action("tag.tapMode")
        t.toolbar.insertAction(t.volume_action, a)
        t._no_click_focus(t.toolbar, a)
        self.target_box = QComboBox()
        self.target_box.setObjectName("transport.tapTarget")
        self.target_box.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        self.target_box.setAccessibleName(translate("Tapping", "打點對象"))
        self.target_box.activated.connect(self._pick_target)
        t.toolbar.insertWidget(t.volume_action, self.target_box)
        # 游標在同時歌詞軌時，對象旁標出是哪一條軌
        self.target_track = QLabel()
        self.target_track.setObjectName("transport.tapTrack")
        self.target_track.setTextFormat(Qt.TextFormat.PlainText)
        self.track_action = t.toolbar.insertWidget(t.volume_action, self.target_track)
        self.track_action.setVisible(False)
        self.refresh_tips()

    def refresh_tips(self):
        """開關與對象的字與提示照目前的快捷鍵（改了快捷鍵之後也叫一次）。"""
        from karastella_studio.helpmenu import plain_name

        self.transport.set_tip("tag.tapMode", plain_name(self.reg.base_text("tag.tapMode")))
        box = self.target_box
        box.clear()
        for x in TARGETS:
            # 選單上的字括號裡是補充說明，這裡只要前面的名稱
            name = plain_name(self.reg.base_text(f"tag.target.{x}"))
            box.addItem(name.split("（")[0].split(" (")[0].split("＝")[0].split(" = ")[0].strip(), x)
        keys = [self.transport.first_key(f"tag.target.{x}") for x in TARGETS]
        box.setToolTip(plain.tip(translate("Tapping", "打點對象（{0}）").format(translate("Transport", "、").join(k for k in keys if k != "—"))))
        self._show_target()
        pad = getattr(self.win, "tap_pad", None)
        if pad is not None:
            pad.refresh_hints()

    def _pick_target(self, i):
        self.set_target(self.target_box.itemData(i))
        self._show_target()
        self.doc.table.setFocus(Qt.FocusReason.OtherFocusReason)

    def _show_target(self):
        """下拉清單跟著目前的對象；打點、打樁模式開著時才能選。"""
        staking = getattr(self.win, "staking", None)
        stake = staking is not None and staking.active
        self.target_box.setEnabled(self.active or stake)
        self.target_box.setCurrentIndex(TARGETS.index("stake" if stake else self.target))

    # ------------------------------------------------------------------ 狀態

    @property
    def active(self):
        return self.state != OFF

    @property
    def busy(self):
        """打點中（播放中，或停止後的寬限時間還沒過完）：吃重的 Python 工作延後（tap-flow §1.2）。"""
        return self.state == LIVE or self._frozen

    @property
    def keys_on(self):
        return self.state in (STANDBY, LIVE)

    def toggle_mode(self):
        if self.active:
            self.exit_mode()
        else:
            self.enter_mode()

    def enter_mode(self):
        t = self.transport
        if t.player is None:
            # 不進入；選單項目不停用，點了也是同樣的說明（tap-flow §1.2）
            self.reg.action("tag.tapMode").setChecked(False)
            self.win.statusBar().showMessage(translate("Tapping", "無法進入打點模式：尚未載入音訊（或音檔遺失、載入失敗）。"), 5000)
            return
        # 打到一半的字先套用（原地改字、翻譯面板）；影響預覽按了取消就不進去
        if not self.doc.settle():
            self.reg.action("tag.tapMode").setChecked(False)
            return
        # 打點時自動補停留字元（space-pullback §7.1 P-2）：第一次進打點模式時說明一次（預設關）
        from karastella_studio import autofill_intro

        self.autofill = autofill_intro.ask(self.win, self.settings)
        try:
            cs = self.doc.session.tap_enter(self.target, self.end_stop)
        except karastella.EditRefused as e:
            self.reg.action("tag.tapMode").setChecked(False)
            self.win.statusBar().showMessage(self._refusal(e), 5000)
            self.editing.sync_mark()
            return
        self.doc.session.tap_set_autofill(self._stall() if self.autofill == "tap" else None)
        self._apply_whole_readings()
        self._enter_state(LIVE if t.playing else STANDBY)
        self.reg.action("tag.tapMode").setChecked(True)
        self.editing._apply(cs, select_only=True)
        focus = QApplication.focusWidget()
        if focus not in self.surfaces:
            self.doc.table.setFocus(Qt.FocusReason.OtherFocusReason)
        self._cal = None
        if self.calibration(t.player) is None:
            from karastella_studio.helpmenu import plain_name
            from karastella_studio.statusbar import show_link

            calibrate = self.reg.action("play.calibrate")
            show_link(
                self.win,
                translate("Tapping", "尚未校正此輸出裝置，打點可能有固定偏差（播放 ▸ 延遲校正…）。"),
                plain_name(calibrate.text()),
                calibrate.trigger,
                8000,
            )
        else:
            self.warn_misaligned()
        self._show()

    def warn_misaligned(self):
        """假名對不上原文的行（PV-163）：打點對象 4 時先說有幾行只會蓋整行假名（歌詞表的行號旁有警示圖示）。
        有說的時候回 True。"""
        if self.target != "kana":
            return False
        n = len(self.doc.table.model_.misaligned())
        if n:
            self.win.statusBar().showMessage(
                translate("Tapping", "有 {0} 行假名與原文不一致：這些行只蓋整行假名（行號旁有警示圖示）").format(n), 8000
            )
        return bool(n)

    def _apply_whole_readings(self):
        """還沒分段的讀音一份一站（`timing.kana_whole_reading`，預設開）交給核心。"""
        s = self.doc.session
        if s is None:
            return
        from karastella_studio.projsettings import effective

        s.tap_set_whole_readings(bool(effective(self.settings, s).get("timing.kana_whole_reading", True)))
        segmenting = getattr(self.win, "segmenting", None)
        if segmenting is not None:
            segmenting.apply_piece_rules()

    def _stall(self):
        """停留字元補完的設定（`[timing] stall_*`，全域疊上這份專案的覆寫）。"""
        from karastella_studio.tidy import stall_options

        o = stall_options(self.settings, self.doc.session)
        o.pop("detect_gap_ms", None)
        return o

    def exit_mode(self, list_now=False):
        """`list_now`：「離開時列出來」的影響預覽馬上開（要離開這份文件時：問未存變更之前先讓你補、再決定存不存）。"""
        if self.state == OFF:
            return
        s = self.doc.session
        s.tap_exit()
        s.tap_set_autofill(None)
        # 「離開打點模式時列出來」：這次蓋過的行裡有能補的才跳影響預覽（沒有就安靜）
        if getattr(self, "autofill", "off") == "exit" and s.tap_touched() > 0:
            tidying = getattr(self.win, "tidying", None)
            if tidying is not None and list_now:
                tidying.open("stall_fill", scope="tapped", quiet=True)
            elif tidying is not None:
                QTimer.singleShot(0, self, lambda: tidying.open("stall_fill", scope="tapped", quiet=True))
        self._grace.stop()
        self._jump_timer.stop()
        self._pending = None
        self._live_until = None
        self._thaw()
        self.state = OFF
        self.reg.action("tag.tapMode").setChecked(False)
        self._show()

    def _enter_state(self, new):
        self.state = new
        if new == LIVE:
            # 寬限時間內又開始播放：不恢復 GC（tap-flow §2.4）
            self._grace.stop()
            self._live_until = None
            self._freeze()

    def _freeze(self):
        if not self._frozen:
            # 進入打點中時不先回收（播放中回收可能讓緊接著的按鍵晚到；tap-flow §1.3）
            gc.freeze()
            gc.disable()
            self._frozen = True

    def _thaw(self):
        if self._frozen:
            gc.unfreeze()
            gc.enable()
            self._frozen = False
            gc.collect()
            self.settled.emit()

    def grace_ms(self):
        cal = self.calibration(self.transport.player) if self.transport.player is not None else None
        return abs(cal or 0.0) + GRACE_EXTRA_MS

    def _playing_changed(self, playing):
        if self.state == OFF:
            return
        if self.state == SUSPENDED:
            # 擱置中：Ctrl+P、媒體鍵照常切換播放，但狀態不變、GC 不凍結（tap-flow §1.2）
            return
        if playing:
            self._enter_state(LIVE)
        elif self.state == LIVE:
            # 寬限時間內遲到的按鍵照樣算這一遍；過了才改成待命的蓋法、恢復 GC
            p = self.transport.player
            g = self.grace_ms()
            self._live_until = p.now_ns() + int(g * 1e6) if p is not None else None
            self.state = STANDBY
            self._grace.start(int(g))
        self._show()

    def _grace_over(self):
        self._live_until = None
        if self.state != LIVE:
            self._thaw()

    def _focus_changed(self, _old, new):
        if self.state == OFF:
            return
        if new in self.surfaces:
            if self.state == SUSPENDED:
                self._enter_state(LIVE if self.transport.playing else STANDBY)
                self._show()
            return
        # 選單列、右鍵選單、下拉清單不算離開（關掉後焦點原地回來）
        if isinstance(new, (QMenuBar, QMenu)) or (new is not None and new.window() is not self.win and isinstance(new.window(), QMenu)):
            return
        # 下拉清單：焦點其實落在彈出框裡的清單（彈出框的子元件），不是彈出框本身
        # （macOS 實測：程式真的在前景時才看得到；背景執行的測試拿不到焦點，原本沒抓到）
        if new is not None and (new.inherits("QComboBoxPrivateContainer") or new.window().inherits("QComboBoxPrivateContainer")):
            return
        if self.state in (STANDBY, LIVE):
            self._grace.stop()
            self._live_until = None
            self._enter_state(SUSPENDED)
            self._thaw()
            self._suspended_by = new
            self._show()

    # ------------------------------------------------------------------ 按鍵

    def _blocked(self, e):
        """打點模式中不作用的單鍵指令（加的指令面單鍵）。"""
        seq = QKeySequence(e.keyCombination())
        for cid in TAP_BLOCKED:
            if any(seq == k for k in self.reg.action(cid).shortcuts()):
                return True
        return False

    def eventFilter(self, obj, e):
        t = e.type()
        if t in (QEvent.Type.ShortcutOverride, QEvent.Type.KeyPress) and self.active and obj in self.surfaces and self._blocked(e):
            # 吃掉：快捷鍵不觸發、歌詞表也不拿去做別的事
            e.accept()
            return True
        if t in (QEvent.Type.ShortcutOverride, QEvent.Type.KeyPress) and self.active and obj in self.surfaces and self._is_paste_key(e):
            # 打點貼上（PV-471）：第一個動作讀音訊時鐘（和蓋章同一條路），再交給時間的複製貼上
            e.accept()
            if t == QEvent.Type.KeyPress and self.keys_on and not e.isAutoRepeat():
                ms = self.heard_ms()
                if ms is not None:
                    self.pasteHeard.emit(ms)
            return True
        if t == QEvent.Type.KeyPress and self.keys_on and is_tap_key(e) and not e.isAutoRepeat():
            # 第一個動作：蓋章（核心先讀音訊時鐘）
            self.stamp()
            self._keyboard_used()
            return True
        if t == QEvent.Type.KeyPress and self.keys_on and is_split_tap_key(e) and not e.isAutoRepeat():
            self.stamp(split=True)
            self._keyboard_used()
            return True
        if t == QEvent.Type.KeyPress and self.active and obj in self.surfaces:
            self._keyboard_used()
        if t == QEvent.Type.ShortcutOverride and self.keys_on and (is_tap_key(e) or is_split_tap_key(e)):
            # 打點鍵不讓任何快捷鍵搶走
            e.accept()
            return True
        if t in (QEvent.Type.ShortcutOverride, QEvent.Type.KeyPress) and self.active and obj in self.surfaces:
            what = tap_mode_arrow(e)
            if what is None and obj in self.pages and not e.modifiers() & ~Qt.KeyboardModifier.KeypadModifier:
                what = PAGE_ARROWS.get(e.key())
            if what is not None:
                # 先攔下快捷鍵（Ctrl+← 平常是倒退、← 是上一個單位），再照打點模式的意思做
                e.accept()
                if t == QEvent.Type.KeyPress:
                    if what.startswith("play."):
                        self.reg.action(what).trigger()
                    else:
                        self.move(what)
                return True
        if t == QEvent.Type.KeyPress and self.active and e.key() == Qt.Key.Key_Escape and obj in self.surfaces:
            if getattr(obj, "_drag", None) is not None:
                return False
            self.exit_mode()
            return True
        return False

    def _keyboard_used(self):
        """改用鍵盤了：快速打點的按鈕改寫鍵盤的按鍵（手把在用時寫手把的）。"""
        pad = getattr(self.win, "gamepad", None)
        if pad is not None:
            pad.keyboard_used()

    def _is_paste_key(self, e):
        seq = QKeySequence(e.keyCombination())
        return any(seq == k for k in self.reg.action("edit.pasteTimes").shortcuts())

    def heard_ms(self):
        """按下這一刻聽到的有效時間（毫秒；和蓋章同一個算法，核心 `tap_heard_ms`）；沒有音訊、還沒開始出聲時 None。"""
        p = self.transport.player
        s = self.doc.session
        if p is None or s is None:
            return None
        cal = self.calibration(p) or 0.0
        playhead = None if self.transport.playing else self.transport.position_ms()
        return s.tap_heard_ms(p, cal, self._live_until, playhead)

    def stamp(self, split=False, at=None, extra_ms=0.0):
        """蓋章；`split`：邊打點邊切（Shift＋打點鍵：先切出游標那一格的第一拍再蓋，暫定 PV-136）。
        `at`：手把按下的時刻（`karastella.Gamepad.take`；沒給＝現在）；`extra_ms`：手把的校正量比鍵盤多多少（quick-tap §3.2）。"""
        if not self.keys_on:
            return
        usage.bump("tap.stamp")
        p = self.transport.player
        s = self.doc.session
        try:
            if p is not None:
                cal = (self.calibration(p) or 0.0) + extra_ms
                pending = self._pending["target"] if self._pending is not None else None
                # 待命時蓋的是播放頭：剛跳轉、時鐘還沒跟上時用畫面知道的目標
                playhead = None if self.transport.playing else self.transport.position_ms()
                cs, st = s.tap_stamp(p, cal, self._live_until, pending, playhead, split=split, at=at)
                if st["jumped"]:
                    self._pending = None
                    self._jump_timer.stop()
            else:
                return
        except karastella.EditRefused as e:
            self.win.statusBar().showMessage(self._refusal(e), 4000)
            self.editing.sync_mark()
            return
        back = p.now_ns() if self.probe is not None else 0
        self.editing._apply(cs)
        applied = p.now_ns() if self.probe is not None else 0
        if self._pending is not None and self._pending.get("line") is None:
            # 跳轉後寬限時間內遲到的一下（值在跳轉前）讓游標前進了：那不是你自己移的，寬限時間過後照樣移到新位置
            self._pending["sel"] = s.selection
        self.stamped.emit(float(st["value"]))
        # 比前一站早、同值：那個單位馬上標出來；重蓋成正常的就拿掉
        out = translate("Tapping", "⚠ 此段讀音早於親文字（或晚於下一個標籤），寫成 @Ruby 時將受限制。")
        late = translate("Tapping", "⚠ 比前一個時間早（或同值）。")
        self.doc.table.model_.mark_stamp(st["at"], late if st["order"] != "ok" else out if st["reading_out"] else None)
        if self.probe is not None:
            self.probe.append((back, applied, p.now_ns()))
        if st["order"] != "ok":
            self.win.statusBar().showMessage(late, 4000)
        elif st["reading_out"]:
            self.win.statusBar().showMessage(out, 4000)
        elif st["reached_end"]:
            self.win.statusBar().showMessage(translate("Tapping", "已到最後（按 Ctrl+← 回到最後一站）。"), 4000)
        self._last_moved = "cursor"
        self._announce()

    def calibration(self, player):
        """這個輸出裝置的校正量（快取；換裝置、進入打點模式、延遲校正存檔後重讀）。"""
        dev = player.device_id
        if self._cal is None or self._cal[0] != dev:
            self._cal = (dev, calibration_ms(self.settings, dev))
        return self._cal[1]

    def forget_calibration(self):
        self._cal = None

    def set_target(self, target):
        if not self.keys_on:
            return
        if target == "stake":
            # 打點對象 5「樁」：換到打樁模式（游標留在同一行）；打樁模式按 1～4 回來
            staking = getattr(self.win, "staking", None)
            if staking is not None:
                staking.enter()
            return
        try:
            cs = self.doc.session.tap_set_target(target)
        except karastella.EditRefused as e:
            # 目前行的假名行時間不獨立時按 3 沒有作用：打點對象不變（tap-flow §1.2）
            self.win.statusBar().showMessage(self._refusal(e), 4000)
            self.editing.sync_mark()
            return
        self.target = target
        self.editing._apply(cs, select_only=True)
        self._show()
        self.warn_misaligned()

    def click(self, track, line, station):
        """打點模式中點選：只移動游標；翻譯、羅馬字列不動（tap-flow §2.1、§7）。"""
        # 連按兩下的第一下也會走到這裡：記下點之前的游標，連按兩下時放回去（double_click）
        self._before_click = self.doc.session.selection
        try:
            cs = self.doc.session.tap_click(track, line, station)
        except karastella.EditRefused as e:
            self.win.statusBar().showMessage(self._refusal(e), 4000)
            self.editing.sync_mark()
            return
        self._cursor_moved(cs)

    def double_click(self, track, line, station):
        """打點模式中連按兩下：播放頭跳到那一站的時間（往回聽幾個字），打點游標放回點之前的位置、不蓋章
        （PV-5 改）。那一站沒有時間時只放回游標。"""
        s = self.doc.session
        sel = s.selection
        if sel is None or tuple(sel[:3]) != (track, line, station):
            self.click(track, line, station)
        t = self.editing.station_time()
        before = getattr(self, "_before_click", None)
        if before is not None and tuple(before[:3]) != (track, line, station):
            try:
                self._cursor_moved(s.tap_click(*before[:3]))
            except karastella.EditRefused:
                pass
        if t is not None and self.transport is not None and self.transport.player is not None:
            # 只動播放頭：游標不跟著跳（moves_cursor=False）
            self.transport.seek(t, moves_cursor=False)

    def move(self, direction):
        dirs = {"left": "prev", "right": "next", "up": "up", "down": "down"}
        try:
            cs = self.doc.session.tap_move(dirs[direction])
        except karastella.EditRefused as e:
            self.win.statusBar().showMessage(self._refusal(e), 4000)
            self.editing.sync_mark()
            return
        self._cursor_moved(cs)

    def restarted(self, cs):
        """「這一行重來」（快速打點）：時間清掉了、游標回到那一行的第一個單位。"""
        self._pending = None
        self._jump_timer.stop()
        self._last_moved = "cursor"
        self.editing._apply(cs)
        self._show()

    def _cursor_moved(self, cs):
        # 你自己移動了游標：跳轉後不再自動移（tap-flow §2.4）；循環目前行的繞回照「還在不在那一行」判斷
        if self._pending is not None and self._pending.get("line") is None:
            self._pending = None
            self._jump_timer.stop()
        self._last_moved = "cursor"
        self.editing._apply(cs, select_only=True)
        self._show()

    # ------------------------------------------------------------------ 跳轉與預捲

    def _jumped(self, ms, moves_cursor):
        """播放頭跳轉（Alt+Home、點時間尺、從這裡播放、循環目前行的繞回）；停止回到起點、倒退／前進、手動 A-B 繞回只算「動了播放頭」（PV-2）。
        停止回到起點另外記（之後的播放不再預捲）。"""
        self._last_moved = "stop" if getattr(self.transport, "stopping", False) else "playhead"
        if not self.active or not moves_cursor:
            return
        if not self.transport.playing:
            self._move_after(ms)
            return
        # 播放中：等聽到新位置、再過寬限時間才移；這段時間內的按鍵由核心照值歸屬。
        # 循環目前行繞回：游標還在那一行（沒移出去）就回到那一行的第一站
        ll = self.transport.loop_line
        line = (ll[0], ll[1]) if ll is not None and abs(ll[2] - float(ms)) < 0.5 else None
        self._pending = {"target": float(ms), "sel": self.doc.session.selection, "line": line}
        p = self.transport.player
        wait = self.grace_ms()
        if p is not None and p.last_jump_ns is not None:
            wait += max(0.0, (p.last_jump_ns - p.now_ns()) / 1e6)
        else:
            wait += 50
        self._jump_timer.start(int(wait))

    def _jump_settled(self):
        pend, self._pending = self._pending, None
        if pend is None or not self.active:
            return
        sel = self.doc.session.selection
        if pend["line"] is not None:
            if sel is None or tuple(sel[:2]) != pend["line"]:
                return
        elif sel != pend["sel"]:
            return
        self._move_after(pend["target"])

    def _move_after(self, ms):
        try:
            cs = self.doc.session.tap_after(round(ms))
        except karastella.EditRefused:
            self.editing.sync_mark()
            return
        self.editing._apply(cs, select_only=True)
        self._show()

    def preroll_start(self):
        """從待命用「播放／暫停」開始播放時的起點（tap-flow §2.5）；不在打點模式時 None（照常播）。"""
        if self.state not in (STANDBY,):
            return None
        t = self.transport
        if self._last_moved == "stop":
            # 停止回到的起點已經含預捲：從那裡直接播，不再往前退（tap-flow §2.5）
            start = float(t.position_ms())
        else:
            base = None
            if self._last_moved != "playhead":
                base = self.doc.session.tap_preroll_base()
            if base is None:
                base = t.position_ms()
            start = max(0.0, float(base) - self.preroll_s * 1000)
        if self.reg.action("play.loop.enable").isChecked() and t.loop_a is not None and t.loop_b is not None and not (t.loop_a <= start <= t.loop_b):
            start = t.loop_a
        return start

    # ------------------------------------------------------------------ 顯示（tap-flow §7）

    def _refusal(self, e):
        why = e.args[0] if e.args else ""
        return {
            "not_station": translate("Tapping", "翻譯、羅馬字軌的行不打點。"),
            "not_reading_line": translate("Tapping", "這一行的假名行與主行共用時間，無法打讀音行（僅假名行時間獨立的行可以）。"),
            "at_end": translate("Tapping", "已到最後（按 Ctrl+← 回到最後一站）。"),
            "no_stations": translate("Tapping", "此文件沒有可打點的行。"),
            "negative_after_offset": translate("Tapping", "⚠ 扣除全曲偏移後為負值，本次未蓋章。"),
            "tap_off": translate("Tapping", "打點模式未開啟。"),
            "not_heard": translate("TapTablet", "尚未開始播放，此次未蓋章"),
        }.get(why) or refusal_text(why)

    def _where(self, sel):
        s = self.doc.session
        r = s.row_of(sel[0], sel[1])
        if r is None:
            return ""
        row = s.rows(r, r + 1)[0]
        line = translate("Editing", "第 {0} 行").format(row[3]) if row[4] is None else translate("LyricsTable", "〈{0}〉 #{1}").format(track_name(row[4]), row[3])
        if isinstance(sel[2], int):
            return line + translate("Editing", "第 {0} 個").format(sel[2] + 1)
        if sel[2] == "end":
            return line + translate("Tapping", "的行尾")
        if sel[2] == "reading_end":
            return line + translate("Tapping", "的假名行行尾")
        if sel[2] == "kana_end":
            return line + translate("Tapping", "的行尾")
        if isinstance(sel[2], tuple) and sel[2][0] == "kana":
            # 照全假名打點（tap-flow §2.7）：那一段假名；也寫原文時註明連同的單位
            got = s.kana_stations(sel[0], sel[1])
            k = sel[2][1]
            if got is not None and k < len(got[0]):
                text = line + translate("Tapping", "的讀音「{0}」").format(got[0][k][1])
                unit = got[0][k][3]
                if unit is not None:
                    text += translate("Tapping", "（連同第 {0} 個單位）").format(unit + 1)
                return text
            return line + translate("Tapping", "的假名行")
        if isinstance(sel[2], tuple):
            got = s.reading_stations(sel[0], sel[1])
            k = sel[2][1]
            if got is not None and k < len(got[0]):
                return line + translate("Tapping", "的讀音「{0}」").format(got[0][k][1])
            return line + translate("Tapping", "的假名行")
        return line + translate("Tapping", "的行頭")

    def _track_label(self):
        sel = self.doc.session.selection
        if sel is None:
            return None
        s = self.doc.session
        r = s.row_of(sel[0], sel[1])
        if r is None:
            return None
        label = s.rows(r, r + 1)[0][4]
        return track_name(label) if label is not None else None

    def _announce(self):
        """游標停在已有時間的站：「將覆寫」（tap-flow §2.3、§7）。"""
        info = self.doc.session.tap_info() if self.active else None
        self.ready = info is not None and self.transport.player is not None
        self.stationChanged.emit()
        self.doc.table.set_tap_face(info)
        kana = info is not None and isinstance(info["at"][2], tuple) and info["at"][2][0] == "kana"
        if info is None or (info["existing"] is None and info["coupled_existing"] is None):
            # 上一站的「將覆寫」不留到沒有時間的站上
            bar = self.win.statusBar()
            if self._warned and bar.currentMessage() == self._warned:
                bar.clearMessage()
            if kana and info["no_reading"]:
                self.win.statusBar().showMessage(translate("Tapping", "{0}：這個單位沒有讀音，只寫原文的開始。").format(self._where(info["at"])), 4000)
            return
        old = [time_text(t) for t in (info["existing"], info["coupled_existing"]) if t is not None]
        text = translate("Tapping", "將覆寫：{0}（原 {1}）").format(self._where(info["at"]), translate("LyricsTable", "、").join(dict.fromkeys(old)))
        if kana and info["no_reading"]:
            text += translate("Tapping", "；這個單位沒有讀音，只寫原文的開始")
        if kana:
            # 連同的單位已寫在位置裡；這一行的第一站另連同行頭（PV-9）
            if info.get("with_head"):
                text += translate("Tapping", "；連同行頭")
        elif info["coupled"] == "head":
            text += translate("Tapping", "；連同行頭")
        elif info["coupled"] == 0:
            text += translate("Tapping", "；連同第一個單位")
        self._warned = text
        self.win.statusBar().showMessage(text, 4000)

    def _show(self):
        name = self._track_label() if self.active else None
        if self.state == OFF:
            text = ""
        elif self.state == LIVE:
            text = translate("Tapping", "打點中（〈{0}〉）／輸入法已關閉").format(name) if name else translate("Tapping", "打點中／輸入法已關閉")
        elif self.state == STANDBY:
            text = (
                translate("Tapping", "打點模式：待命（〈{0}〉；未播放）／按 Space 開始（將預捲）；Shift＋打點鍵＝邊蓋邊切；5 或 Ctrl+Shift+T＝先打樁再蓋").format(name)
                if name
                else translate("Tapping", "打點模式：待命（未播放）／按 Space 開始（將預捲）；Shift＋打點鍵＝邊蓋邊切；5 或 Ctrl+Shift+T＝先打樁再蓋")
            )
        else:
            w = getattr(self, "_suspended_by", None)
            what = (w.accessibleName() or w.objectName() or w.metaObject().className()) if w is not None else translate("Tapping", "其他程式")
            text = translate("Tapping", "⚠ 打點已擱置：焦點在〈{0}〉").format(what)
        if text and self.state in (LIVE, STANDBY) and self.target != "line":
            # 這一行要按幾下（PV-164）：游標在第幾站／共幾站
            pos = self.doc.session.tap_line_position()
            if pos is not None:
                text += translate("Tapping", "／這一行第 {0}／{1} 站").format(pos[0] + 1, pos[1])
        self.label.setText(text)
        self.target_track.setText(translate("Validation", "〈{0}〉").format(name) if name else "")
        self.track_action.setVisible(bool(name))
        self._show_target()
        self.stateChanged.emit(self.state)
        self.doc.table.set_notice(text + translate("Tapping", "。按一下歌詞表即可繼續打點。") if self.state == SUSPENDED else "")
        if not self.active:
            self.doc.table.set_tap_face(None)
        elif self.state != SUSPENDED:
            self._announce()
