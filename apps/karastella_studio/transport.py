"""音檔與播放：傳輸控制列、「播放」選單、載入與重新定位音訊（studio-ui §1.5、§2.2、§4；dialogs §3）。

- 音訊都在核心：載入（讀檔、雜湊、解碼、轉成裝置的取樣率）在背景執行緒，狀態列顯示真實進度與「取消」；
  播放器的時鐘與事件也在核心。
- 播放器的事件（開始、暫停、曲尾、跳轉生效、被外部停止）經作業系統的事件物件通知（Windows：QWinEventNotifier），
  不輪詢；時間顯示只在播放中用計時器更新（閒置時不耗 CPU，SP5）。
- 專案記的音檔：開專案時照「相對路徑 → 絕對路徑」找，程式不自己去搜磁碟；找不到就寫「遺失」，
  「重新定位音訊…」選檔後以雜湊比對（dialogs §3）。
- 傳輸控制列的按鈕、速度、音量點擊不取焦點（`Qt.TabFocus`；tap-flow §1.3）。
- 播放鍵在指令面（歌詞表）是 Space、Shift+Space、，／．、Alt+Home、－／＝、＼；全域只有 Ctrl+P 與媒體鍵（studio-ui §4）。
"""

import time
from pathlib import Path

import karastella
from karastella_qt import filedlg, jobs, plain
from karastella_qt.fieldnames import spoken
from karastella_qt.i18n import translate
from karastella_qt.texts import clock_text, code_text, file_label, time_text
from PySide6.QtCore import QObject, Qt, QTimer, Signal
from PySide6.QtGui import QActionGroup, QFontDatabase, QGuiApplication, QKeySequence, QShortcut
from PySide6.QtWidgets import (
    QComboBox,
    QHBoxLayout,
    QInputDialog,
    QLabel,
    QMessageBox,
    QProgressBar,
    QSlider,
    QToolBar,
    QToolButton,
    QWidget,
)

from karastella_studio.lyrics_table import track_name

# 作業系統分開記「載入音訊」對話框的位置（karastella-shell 的 client_guid）
AUDIO_GUID = 0x6B6F746F_6E6F_6861_0005_000000000001
# 解碼器開的格式（karastella-audio：Symphonia 的 aac、flac、isomp4、mp3、ogg（Vorbis）、pcm）
AUDIO_PATTERNS = ["*.wav", "*.flac", "*.mp3", "*.m4a", "*.mp4", "*.aac", "*.ogg", "*.oga"]
SPEEDS = {
    "play.speed.050": 0.5,
    "play.speed.075": 0.75,
    "play.speed.100": 1.0,
    "play.speed.125": 1.25,
    "play.speed.150": 1.5,
}
# 自訂速度的範圍（studio-ui §1.5：0.5×–1.5×）
MIN_SPEED, MAX_SPEED = 0.5, 1.5
# 倒退／前進的步距（毫秒；設定 editor.seek_step_*_ms，暫定 PV-142）：不加修飾 3 秒（約一句）、Shift 1 秒、
# Ctrl 10 秒、Alt 0.5 秒
SEEK_STEPS = {"": 3000, "shift": 1000, "ctrl": 10000, "alt": 500}
SEEK_KEYS = {"": "editor.seek_step_ms", "shift": "editor.seek_step_shift_ms", "ctrl": "editor.seek_step_ctrl_ms", "alt": "editor.seek_step_alt_ms"}
# 同時按好幾個修飾鍵時照這個順序取第一個
SEEK_MODS = (("alt", Qt.KeyboardModifier.AltModifier), ("ctrl", Qt.KeyboardModifier.ControlModifier), ("shift", Qt.KeyboardModifier.ShiftModifier))


def seek_steps(loaded=None):
    """目前設定的步距（毫秒）：讀不到或不合理的照預設。"""
    out = dict(SEEK_STEPS)
    if loaded is not None:
        for k, key in SEEK_KEYS.items():
            v = loaded.get(key)
            if isinstance(v, int) and not isinstance(v, bool) and 100 <= v <= 60000:
                out[k] = v
    return out


def seek_step(mods=None, steps=None):
    """倒退／前進的步距（毫秒）：照按下時的修飾鍵；沒有（含從選單、按鈕點）時用不加修飾的那一個。"""
    if mods is None:
        mods = QGuiApplication.keyboardModifiers()
    steps = steps or SEEK_STEPS
    for name, m in SEEK_MODS:
        if mods & m:
            return steps[name]
    return steps[""]
VOLUME_STEP = 10
# 跳轉送出後，最多等時鐘跟上這麼久（秒），之後一律照時鐘（position_ms）
SEEK_TRUST_S = 1.0
# 重新定位時「長度相同」的容許差（暫定）
SAME_LENGTH_MS = 5
# 長度不同時列出幾行超出曲長的時間
BEYOND_LIST = 10
# 播放中更新時間顯示的間隔
TICK_MS = 33
# 指令面的播放鍵（Space 另外掛：它的 QAction 是全域的 Ctrl+P）
SURFACE = (
    "play.stop",
    "play.back",
    "play.forward",
    "play.home",
    "play.loop.setA",
    "play.loop.setB",
    "play.loop.line",
    # －／＝、＼ 沒有修飾鍵：只在指令面有效，改字時不搶
    "play.speed.slower",
    "play.speed.faster",
    "play.loop.enable",
    # P、G、Shift+L
    "play.selection",
    "play.toSelection",
    "play.loop.selection",
)
# 沒有打點模式提供時的寬限時間（tap-flow §2.4：校正量＋300 ms）
GRACE_DEFAULT_MS = 300


def speed_text(v):
    return translate("Transport", "{0}×").format(f"{v:g}")


class LoadProgress(QWidget):
    """狀態列裡的長時間工作：說明、真實進度、取消（studio-ui §1.6、gui-style §5）。"""

    def __init__(self, parent=None):
        super().__init__(parent)
        self.setObjectName("status.audioLoad")
        self.label = QLabel()
        self.label.setTextFormat(Qt.TextFormat.PlainText)
        self.bar = QProgressBar()
        self.bar.setRange(0, 1000)
        self.bar.setMaximumWidth(160)
        self.bar.setTextVisible(False)
        self.cancel = QToolButton()
        self.cancel.setObjectName("status.audioLoad.cancel")
        self.cancel.setText(translate("Transport", "取消"))
        self.cancel.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        row = QHBoxLayout(self)
        row.setContentsMargins(0, 0, 0, 0)
        row.addWidget(self.label)
        row.addWidget(self.bar)
        row.addWidget(self.cancel)
        self._job = None
        self._timer = QTimer(self)
        self._timer.setInterval(100)
        self._timer.timeout.connect(self._poll)
        self.cancel.clicked.connect(self._cancel)
        self.hide()

    def start(self, text, job):
        self._job = job
        self.label.setText(text)
        self.bar.setRange(0, 1000)
        self.bar.setValue(0)
        self.cancel.setEnabled(True)
        self.show()
        self._timer.start()

    def stop(self):
        self._timer.stop()
        self._job = None
        self.hide()

    def _poll(self):
        if self._job is None:
            return
        p = self._job.progress()
        if p is None:
            # 音檔沒寫總長：不確定的進度
            self.bar.setRange(0, 0)
        else:
            self.bar.setRange(0, 1000)
            self.bar.setValue(int(p * 1000))

    def _cancel(self):
        if self._job is not None:
            self._job.cancel()
            self.cancel.setEnabled(False)


class Transport(QObject):
    # 播放頭（毫秒）：播放中每次更新、跳轉生效、暫停時
    positionChanged = Signal(float)
    # 音檔換了（載入、放掉、狀態改變）：時間軸重畫波形與空狀態
    audioChanged = Signal()
    # 載入或重新定位了音檔（打點模式關閉，tap-flow §1.1）
    audioReplaced = Signal()
    # 播放狀態改變（打點模式「待命 ↔ 打點中」唯一的切換來源，tap-flow §1.3）
    playingChanged = Signal(bool)
    # 播放頭跳轉：(目標毫秒, 打點游標要不要跟著移)——停止回到起點只算「動了播放頭」
    jumped = Signal(float, bool)

    def __init__(self, win, document, registry, editing=None, settings=None):
        super().__init__(win)
        # 「檢視 ▸ 時間格式」（viewprefs 設定）
        self.time_format = "mmss"
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.settings = settings
        self.logger = getattr(document, "logger", None)
        self.data = None
        self.player = None
        # none、loading、ready、missing（找不到）、failed（載入失敗或取消）、no_output（開不了輸出裝置）
        self.state = "none"
        # 最近一次載入失敗：（檔名, 原因）；時間軸寫出來（studio-ui §1.7）
        self.failure = None
        self.playing = False
        self.start_ms = 0.0
        # stop 發 jumped 的那一刻是 True
        self.stopping = False
        self.loop_a = None
        self.loop_b = None
        self.rate = 1.0
        self.volume = 100
        self.muted = False
        # 「播放 ▸ 混入點擊音」：每個時間標籤響一下（同一個輸出流；tech-stack §2）
        self.clicks = False
        loaded = settings.load() if settings is not None else None
        self.device = loaded.get("audio.output_device") if loaded is not None else None
        self._loading = None
        self._notifier = None
        # 右鍵選單的位置（「從這裡播放」等位置相依的指令；studio-ui §3.1）
        self._seek_target = None
        self._seek_at = 0.0
        self.context_ms = 0.0
        self._spaces = []
        # 打點模式：從待命開始播放時的起點（預捲；tap-flow §2.5）；None＝照常
        self.preroll = None
        # 寬限時間（毫秒）：打點模式照這個裝置的校正量算
        self.grace_ms = lambda: GRACE_DEFAULT_MS
        self.preroll_s = float(loaded.get("tap.preroll_s", 2)) if loaded is not None else 2.0
        # 播放頭的步距：按鍵時才讀設定（選項改了馬上生效）
        self._seek_steps = lambda: seek_steps(self.settings.load() if self.settings is not None else None)
        # 循環目前行：(軌 id, 行 id, 行的有效開始)；手動的 A-B 時 None
        self.loop_line = None
        # 播放選取範圍：播到這裡就停（有效時間；None＝不停）
        self._stop_at = None
        self._timer = QTimer(self)
        self._timer.setInterval(TICK_MS)
        self._timer.timeout.connect(self._tick)
        self._kick = QTimer(self)
        self._kick.setSingleShot(True)
        self._kick.setInterval(0)
        self._kick.timeout.connect(self._drain)

        self.progress = LoadProgress()
        win.statusBar().addWidget(self.progress)
        self.device_label = QLabel()
        self.device_label.setObjectName("status.device")
        self.device_label.setTextFormat(Qt.TextFormat.PlainText)
        win.statusBar().addPermanentWidget(self.device_label)
        self._build_toolbar()
        self._connect()
        document.sessionChanged.connect(self.on_session)
        self._refresh()

    # ------------------------------------------------------------------ 介面

    def _build_toolbar(self):
        tb = QToolBar(translate("Transport", "傳輸控制列"), self.win)
        tb.setObjectName("toolbar.transport")
        self.win.addToolBar(Qt.ToolBarArea.TopToolBarArea, tb)
        self.toolbar = tb
        for cid in ("play.home", "play.back", "play.toggle", "play.stop", "play.forward"):
            self._toolbar_action(tb, cid)
        self.time_label = QLabel()
        self.time_label.setObjectName("transport.time")
        self.time_label.setTextFormat(Qt.TextFormat.PlainText)
        self.time_label.setFont(QFontDatabase.systemFont(QFontDatabase.SystemFont.FixedFont))
        self.time_label.setContentsMargins(8, 0, 8, 0)
        tb.addWidget(self.time_label)
        self.speed_box = QComboBox()
        self.speed_box.setObjectName("transport.speed")
        # 報讀的名稱自己給：從工具提示取的會帶著快捷鍵，改了按鍵之後還念舊的
        self.speed_box.setAccessibleName(spoken(translate("Menu", "速度(&D)", "menu.play.speed")))
        self.speed_box.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        for v in SPEEDS.values():
            self.speed_box.addItem(speed_text(v), v)
        self.speed_box.activated.connect(lambda i: self.set_speed(self.speed_box.itemData(i)))
        tb.addWidget(self.speed_box)
        self._toolbar_action(tb, "play.loop.enable")
        self.volume_slider = QSlider(Qt.Orientation.Horizontal)
        self.volume_slider.setObjectName("transport.volume")
        self.volume_slider.setRange(0, 100)
        self.volume_slider.setValue(self.volume)
        self.volume_slider.setMaximumWidth(120)
        self.volume_slider.setFocusPolicy(Qt.FocusPolicy.TabFocus)
        self.volume_slider.setToolTip(translate("Transport", "音量"))
        self.volume_slider.valueChanged.connect(self.set_volume)
        # 打點模式的開關與打點對象接在音量前面（Tapping 建好時放進來，studio-ui §1.5）
        self.volume_action = tb.addWidget(self.volume_slider)
        self.audio_label = QLabel()
        self.audio_label.setObjectName("transport.audio")
        self.audio_label.setTextFormat(Qt.TextFormat.PlainText)
        self.audio_label.setContentsMargins(8, 0, 0, 0)
        tb.addWidget(self.audio_label)
        self.refresh_tips()

    def _toolbar_action(self, tb, cid):
        a = self.reg.action(cid)
        tb.addAction(a)
        self._no_click_focus(tb, a)

    @staticmethod
    def _no_click_focus(tb, a):
        """工具列上的按鈕點了不取焦點（studio-ui §1.5：打點中點它們不會擱置），Tab 仍可移入。"""
        w = tb.widgetForAction(a)
        if w is not None:
            w.setFocusPolicy(Qt.FocusPolicy.TabFocus)

    def _keys(self, cid):
        return [k.toString(QKeySequence.SequenceFormat.NativeText) for k in self.reg.action(cid).shortcuts() if not k.isEmpty()]

    def first_key(self, cid):
        """這個指令目前的第一組快捷鍵；沒有指派時「—」。"""
        return next(iter(self._keys(cid)), "—")

    def set_tip(self, cid, label):
        """工具列按鈕的字與提示：「停止（Shift+Space）」——名稱＋目前的快捷鍵。"""
        a = self.reg.action(cid)
        a.setIconText(label)
        keys = self._keys(cid) + (["Space"] if cid == "play.toggle" else [])
        a.setToolTip(plain.tip(translate("Transport", "{0}（{1}）").format(label, translate("Transport", "、").join(keys)) if keys else label))

    def refresh_tips(self):
        """工具列的字與提示照目前的快捷鍵與步距（改了快捷鍵、改了選項之後也叫一次）。"""
        step = f"{seek_step(Qt.KeyboardModifier.NoModifier, self._seek_steps()) / 1000:g}"
        for cid, label in (
            ("play.home", translate("Transport", "開頭")),
            ("play.back", translate("Transport", "−{0} 秒").format(step)),
            ("play.toggle", translate("Transport", "播放／暫停")),
            ("play.stop", translate("Transport", "停止")),
            ("play.forward", translate("Transport", "+{0} 秒").format(step)),
            ("play.loop.enable", translate("Transport", "A-B 循環")),
        ):
            self.set_tip(cid, label)
        self.speed_box.setToolTip(
            plain.tip(translate("Transport", "速度（{0} 降一級、{1} 升一級）").format(self.first_key("play.speed.slower"), self.first_key("play.speed.faster")))
        )
        self._loop_tip()

    def _loop_tip(self):
        loop = self.reg.action("play.loop.enable")
        if self.loop_a is not None or self.loop_b is not None:
            a = time_text(self.loop_a) if self.loop_a is not None else "—"
            b = time_text(self.loop_b) if self.loop_b is not None else "—"
            loop.setToolTip(plain.tip(translate("Transport", "A-B 循環：{0}～{1}").format(a, b)))
        else:
            loop.setToolTip(
                plain.tip(translate("Transport", "A-B 循環（先設定 A 點（{0}）與 B 點（{1}））").format(self.first_key("play.loop.setA"), self.first_key("play.loop.setB")))
            )

    def _connect(self):
        reg = self.reg
        def on(cid, fn):
            reg.action(cid).triggered.connect(fn)

        on("file.loadAudio", self.load_dialog)
        on("file.relinkAudio", self.relink_dialog)
        on("play.toggle", self.toggle)
        on("play.stop", self.stop)
        on("play.back", lambda: self.step(-seek_step(steps=self._seek_steps())))
        on("play.forward", lambda: self.step(seek_step(steps=self._seek_steps())))
        on("play.home", lambda: self.seek(0))
        on("play.toSelection", self.to_selection)
        self.speed_group = QActionGroup(self)
        self.speed_group.setExclusive(True)
        for cid, v in SPEEDS.items():
            a = reg.action(cid)
            self.speed_group.addAction(a)
            a.triggered.connect(lambda _=False, v=v: self.set_speed(v))
        on("play.speed.custom", self.custom_speed)
        on("play.speed.slower", lambda: self.step_speed(-1))
        on("play.speed.faster", lambda: self.step_speed(1))
        reg.action("play.loop.enable").toggled.connect(self.set_loop_enabled)
        on("play.loop.setA", lambda: self.set_a())
        on("play.loop.setB", lambda: self.set_b())
        on("play.loop.clear", self.clear_loop)
        on("play.loop.line", self.loop_current_line)
        on("play.selection", self.play_selection)
        on("play.loop.selection", self.loop_selection)
        on("play.calibrate", self.calibrate)
        on("tag.setToPlayhead", self.set_to_playhead)
        on("context.playHere", lambda: self.play_from(self.context_ms))
        on("context.playheadHere", lambda: self.seek(self.context_ms))
        on("context.loopAHere", lambda: self.set_a(self.context_ms))
        on("context.loopBHere", lambda: self.set_b(self.context_ms))
        on("play.volume.up", lambda: self.set_volume(self.volume + VOLUME_STEP))
        on("play.volume.down", lambda: self.set_volume(self.volume - VOLUME_STEP))
        reg.action("play.volume.mute").toggled.connect(self.set_muted)
        reg.action("play.click").toggled.connect(self.set_clicks)
        self.editing.applied.connect(lambda _cs: self._apply_clicks())
        self.doc.sessionChanged.connect(self._apply_clicks)
        self.add_surface(self.doc.table)
        menu = getattr(self.win, "menus", {}).get("menu.play.device")
        if menu is not None:
            menu.aboutToShow.connect(lambda: self._fill_devices(menu))

    def set_clicks(self, on):
        self.clicks = bool(on)
        self._apply_clicks()

    def click_times(self):
        """要響的位置（毫秒）：主軌與同時歌詞軌每個有自己時間的單位的開始（PV-67）。"""
        s = self.doc.session
        if s is None:
            return []
        duration = self.data.duration_ms if self.data is not None else None
        return sorted({float(sp[5]) for sp in s.timeline_spans(0, 2**31 - 1, simultaneous=True, translation=False, duration_ms=duration) if sp[8]})

    def _apply_clicks(self):
        p = self.player
        if p is None:
            return
        p.set_clicks(self.click_times() if self.clicks else None)

    def add_surface(self, widget):
        """指令面（歌詞表、時間軸、預覽）：播放鍵在它本身有焦點時有效（studio-ui §4.1）。"""
        for cid in SURFACE:
            self.reg.surface(cid, widget)
        # Space：指令面的播放／暫停（它的 QAction 掛的是全域的 Ctrl+P 與媒體鍵）
        space = QShortcut(QKeySequence("Space"), widget)
        space.setContext(Qt.ShortcutContext.WidgetShortcut)
        space.activated.connect(self.reg.action("play.toggle").trigger)
        self._spaces.append(space)

    def _refresh(self):
        """依狀態更新按鈕、文字與狀態列。"""
        has = self.player is not None
        for cid in ("play.toggle", "play.stop", "play.back", "play.forward", "play.home", "play.toSelection", "play.loop.setA", "play.loop.setB", "play.selection", "play.loop.selection"):
            # 沒有音訊時不停用：按了在狀態列說明原因（studio-ui §3.1）
            self.reg.action(cid).setEnabled(True)
        ref = self.doc.session.audio()
        self.reg.action("file.relinkAudio").setEnabled(ref is not None and self.data is None and self.state != "loading")
        name = (ref or {}).get("file_name") or ""
        if self.data is not None:
            name = file_label(str(self.data.path))
            text = name if self.state == "ready" else translate("Transport", "{0}（無法播放）").format(name)
        elif self.state == "loading":
            text = translate("Transport", "載入中…")
        elif self.state == "missing":
            text = translate("Transport", "音檔遺失：{0}").format(name)
        elif ref is not None:
            text = translate("Transport", "音檔未載入：{0}").format(name)
        else:
            text = translate("Transport", "尚未載入音訊（Ctrl+Shift+O）")
        self.audio_label.setText(text)
        self.audio_label.setToolTip(plain.tip(self.data.path if self.data is not None else (ref or {}).get("absolute")))
        if has:
            from karastella_studio.calibration import device_text

            self.device_label.setText(device_text(self.settings, self.player))
        else:
            self.device_label.setText("")
        self._loop_tip()
        self._sync_speed()
        self._update_time()
        self.audioChanged.emit()

    def _update_time(self):
        if self.player is not None:
            # 剛跳過位置時照要跳去的位置：音訊時鐘差一個輸出延遲才走到，停著的時候之後也不會再有通知
            pos = self.position_ms()
            if self._stop_at is not None and self.playing and pos >= self._stop_at:
                # 播放選取範圍：播到結束就停（在播放頭的更新間隔內）
                self._stop_at = None
                self.player.pause()
                self._set_playing(False)
            f = self.time_format
            self.time_label.setText(translate("Transport", "{0} / {1}").format(clock_text(int(pos), f), clock_text(self.data.duration_ms, f)))
            self.positionChanged.emit(pos)
        elif self.data is not None:
            f = self.time_format
            self.time_label.setText(translate("Transport", "{0} / {1}").format(clock_text(0, f), clock_text(self.data.duration_ms, f)))
        else:
            self.time_label.setText(translate("Transport", "--:--.--- / --:--.---"))

    def set_time_format(self, fmt):
        """「檢視 ▸ 時間格式」：`mmss` 或 `seconds`（studio-ui §2.2：傳輸控制列的時間顯示）。"""
        self.time_format = "seconds" if fmt == "seconds" else "mmss"
        self._update_time()

    def _sync_speed(self):
        for cid, v in SPEEDS.items():
            a = self.reg.action(cid)
            a.setChecked(abs(v - self.rate) < 1e-9)
        i = self.speed_box.findData(self.rate)
        if i < 0:
            # 自訂的速度：放在清單最後一項（只留一個）
            last = self.speed_box.count() - 1
            if self.speed_box.itemData(last) not in SPEEDS.values():
                self.speed_box.removeItem(last)
            self.speed_box.addItem(speed_text(self.rate), self.rate)
            i = self.speed_box.count() - 1
        self.speed_box.setCurrentIndex(i)

    def _say(self, text, ms=4000):
        self.win.statusBar().showMessage(text, ms)

    # ------------------------------------------------------------------ 文件與音檔

    def on_session(self):
        """換了一份文件：放掉原本的音訊，照新文件記的音檔去找（相對路徑 → 絕對路徑）。"""
        self._drop_player()
        self.data = None
        self.state = "none"
        # 最近一次載入失敗：（檔名, 原因）；時間軸寫出來（studio-ui §1.7）
        self.failure = None
        self.loop_a = self.loop_b = None
        self.reg.action("play.loop.enable").setChecked(False)
        if self._loading is not None:
            self._loading.cancel()
            self._loading = None
            self.progress.stop()
        ref = self.doc.session.audio()
        if ref is not None and ref["embedded"]:
            # 專案檔裡嵌入的優先：一定是綁定的那一個
            self._load(Path(ref.get("file_name") or ""), "embedded", ref)
            return
        if ref is not None:
            for c in ref["candidates"]:
                if Path(c).is_file():
                    self._load(Path(c), "auto", ref)
                    return
        if ref is not None:
            self.state = "missing"
            if at := ref.get("held_back"):
                self._say(translate("Transport", "音檔位於網路位置，未自動開啟：{0}。請使用「檔案 ▸ 重新定位音訊…」指定。").format(at), 12000)
            else:
                self._say(code_text("audio.missing", {"path": ref.get("absolute") or ref.get("path") or ""}), 8000)
            if self.logger is not None:
                self.logger.event("warning", "audio.missing", "audio file not found", path=str(ref.get("absolute") or ref.get("path") or ""))
        self._refresh()

    def load_dialog(self):
        path = self._choose(translate("Transport", "載入音訊"))
        if path is not None:
            self.load_path(path)

    def relink_dialog(self):
        ref = self.doc.session.audio()
        if ref is None:
            return
        path = self._choose(translate("Transport", "重新定位音訊：{0}").format(ref.get("file_name") or ""))
        if path is not None:
            self._load(path, "relink", ref)

    def load_path(self, path):
        """載入並綁定音檔（「載入音訊…」：綁定或更換）。已經綁定、而且歌詞有時間時比對長度與雜湊（dialogs §3）：不一樣先問。"""
        bound = self.doc.session.audio()
        self._load(Path(path), "load", bound if bound is not None and self.times_beyond(-1) else None)

    def _choose(self, title):
        wd = getattr(self.win, "workdir", None)
        paths = filedlg.file_open(
            self.win,
            title=title,
            folder=str(wd.path) if wd is not None and wd.path is not None else None,
            client_guid=AUDIO_GUID,
            filters=[
                (translate("Transport", "音訊檔"), AUDIO_PATTERNS),
                (translate("Transport", "所有檔案"), ["*.*"]),
            ],
        )
        return Path(paths[0]) if paths else None

    def _load(self, path, mode, expect):
        """mode：load（綁定新的）、relink（重新定位，比對雜湊）、auto（開專案時找到記的那一個，比對雜湊）、
        embedded（專案檔裡嵌入的那一份；path 只是名稱）。"""
        if self._loading is not None:
            self._say(translate("Transport", "還在載入上一個音檔，請稍候。"), 3000)
            return
        session = self.doc.session
        job = session.embedded_load(self.device) if mode == "embedded" else karastella.AudioLoad(str(path), self.device)
        self._loading = job
        before = self.state
        self.state = "loading"
        self.failure = None
        self.progress.start(translate("Transport", "載入音訊：{0}").format(file_label(path)), job)
        self._refresh()

        def done(data):
            if self._loading is not job or self.doc.session is not session:
                return
            self._loading = None
            self.progress.stop()
            self._loaded(data, mode, expect)

        def failed(err):
            if self._loading is not job or self.doc.session is not session:
                return
            self._loading = None
            self.progress.stop()
            self._load_failed(err, path, mode, before)

        jobs.run(job.run, done, failed)

    def _loaded(self, data, mode, expect):
        s = self.doc.session
        path = Path(str(data.path))
        settings = getattr(self.win, "settings", None)
        if mode in ("load", "relink") and settings is not None:
            # 使用者自己指定的：之後專案檔記著同一台主機上的音檔就直接開
            settings.host_used(path)
        if mode in ("load", "relink", "auto") and expect is not None and expect.get("sha256") and data.sha256 != expect["sha256"]:
            if not self.confirm_mismatch(data, expect):
                self.state = "missing" if mode == "auto" or self.data is None else "ready"
                if mode == "auto":
                    self._say(translate("Transport", "沒有綁定：{0} 和專案記的音檔不同。").format(file_label(path)), 6000)
                self._refresh()
                return
            s.set_audio(str(path), data.sha256, data.duration_ms)
        elif mode == "embedded":
            pass
        elif mode == "auto":
            # 找到的是記的那一個：只更新絕對路徑（專案和音檔一起搬了時，下次存檔的相對路徑才算得對；不算改動）
            s.audio_found(str(path))
        else:
            s.set_audio(str(path), data.sha256, data.duration_ms)
        self._drop_player()
        self.data = data
        self._open_player()
        self.audioReplaced.emit()
        if data.skipped_packets:
            self._say(translate("Transport", "音檔中有 %n 個毀損的片段已略過，該處將以靜音播放。", None, data.skipped_packets), 8000)
        elif mode not in ("auto", "embedded"):
            # 長度與取樣率（dialogs §3）
            rate = f"{data.sample_rate / 1000:g}"
            self._say(translate("Transport", "已載入音訊：{0}（{1}，{2} kHz）").format(file_label(path), time_text(data.duration_ms), rate), 4000)
        self.doc._show()

    def _load_failed(self, err, path, mode, before):
        code, args, message = ("", "{}", str(err))
        if isinstance(err, karastella.AudioFailed) and len(err.args) == 3:
            code, args, message = err.args
        if code == "cancelled":
            self.state = before if self.data is not None else ("failed" if mode in ("auto", "embedded") else before)
            self._say(translate("Transport", "已取消載入音訊。"), 4000)
            self._refresh()
            return
        self.state = "ready" if self.data is not None else "failed"
        if self.logger is not None:
            self.logger.event("warning", code or "audio.decode_failed", message, path=str(path))
        import json

        try:
            parsed = json.loads(args)
        except ValueError:
            parsed = {}
        text = code_text(code, parsed) if code else message
        self.failure = (file_label(path), text) if self.data is None else None
        self._refresh()
        self._say(translate("Transport", "音訊載入失敗：{0}").format(text), 8000)
        box = QMessageBox(QMessageBox.Icon.Warning, translate("Transport", "無法載入音訊"), text, QMessageBox.StandardButton.Ok, self.win)
        box.setTextFormat(Qt.TextFormat.PlainText)
        box.setInformativeText(str(path))
        box.exec()

    def confirm_mismatch(self, data, expect):
        """選的音檔和專案記的雜湊不同（dialogs §3）：說明可能的原因，問要不要仍然綁定。"""
        exp, act = expect.get("duration_ms"), data.duration_ms
        args = {"path": str(data.path)}
        if exp is None or abs(exp - act) <= SAME_LENGTH_MS:
            text = code_text("audio.hash_mismatch", args)
            info = translate("Transport", "可能是重新編碼（時間可能相差數十毫秒），或是不同版本（可能完全無法對應）。")
        else:
            text = code_text("audio.length_mismatch", {**args, "expected": exp, "actual": act})
            beyond = self.times_beyond(act)
            info = translate("Transport", "長度不同：時間可能不一致。")
            if beyond:
                info += "\n" + translate("Transport", "超出新曲長的時間：") + "\n" + "\n".join(beyond)
        box = QMessageBox(QMessageBox.Icon.Warning, translate("Transport", "音檔不同"), text, QMessageBox.StandardButton.NoButton, self.win)
        box.setTextFormat(Qt.TextFormat.PlainText)
        box.setInformativeText(info)
        bind = box.addButton(translate("Transport", "仍要綁定（時間可能不一致）"), QMessageBox.ButtonRole.AcceptRole)
        cancel = box.addButton(QMessageBox.StandardButton.Cancel)
        box.setDefaultButton(cancel)
        box.exec()
        return box.clickedButton() is bind

    def times_beyond(self, limit_ms):
        """有時間超出 `limit_ms` 的行（最多列 BEYOND_LIST 行，其餘寫「另有 n 行」）。"""
        s = self.doc.session
        out, more = [], 0
        for row in s.rows(0, s.row_count()):
            times = [t for t in (row[5], row[10], *(u[2] for u in row[7] or ())) if t is not None]
            if not times or max(times) <= limit_ms:
                continue
            if len(out) >= BEYOND_LIST:
                more += 1
                continue
            where = translate("Editing", "第 {0} 行").format(row[3]) if row[4] is None else translate("LyricsTable", "〈{0}〉 #{1}").format(track_name(row[4]), row[3])
            out.append(translate("Transport", "{0}：{1}").format(where, time_text(max(times))))
        if more:
            out.append(translate("Transport", "另有 %n 行", None, more))
        return out

    # ------------------------------------------------------------------ 播放器

    def _set_playing(self, v):
        v = bool(v)
        if v != self.playing:
            self.playing = v
            self.playingChanged.emit(v)

    def _open_player(self, at_ms=0.0, play=False):
        self._set_playing(False)
        try:
            p = karastella.Player(self.data, self.device)
        except karastella.AudioFailed as e:
            reason = self._reason(e)
            if self.device is not None and reason == "device_not_found":
                # 選的裝置不在了：改用系統預設，設定不改（裝置插回來時照用）
                self._say(code_text("audio.output_failed", {"reason": reason}), 6000)
                try:
                    p = karastella.Player(self.data, None)
                except karastella.AudioFailed as e2:
                    return self._no_output(e2)
            else:
                return self._no_output(e)
        self.player = p
        self.state = "ready"
        p.set_gain(self._gain())
        p.set_rate(self.rate)
        self._apply_loop()
        self._apply_clicks()
        if at_ms:
            self._seek_player(at_ms)
        h = p.event_handle
        if h is not None:
            import shiboken6
            from PySide6.QtCore import QWinEventNotifier

            n = QWinEventNotifier(shiboken6.VoidPtr(h), self)
            # activated(HANDLE) 的參數 PySide6 轉不成 Python 物件：接到計時器（同 karastella_qt.instance）
            n.activated.connect(self._kick.start)
            n.setEnabled(True)
            self._notifier = n
        if play:
            self._play()
        self._refresh()

    @staticmethod
    def _reason(e):
        import json

        try:
            return json.loads(e.args[1]).get("reason", "")
        except (IndexError, ValueError, AttributeError):
            return ""

    def _no_output(self, e):
        self.player = None
        self.state = "no_output"
        self._say(code_text("audio.output_failed", {"reason": self._reason(e)}), 8000)
        if self.logger is not None:
            self.logger.event("warning", "audio.output_failed", e.args[2] if len(e.args) > 2 else str(e))
        self._refresh()

    def _drop_player(self):
        """放掉播放器：先關通知物件，再釋放播放器。"""
        if self._notifier is not None:
            self._notifier.setEnabled(False)
            self._notifier.deleteLater()
            self._notifier = None
        self._kick.stop()
        self._timer.stop()
        self.player = None
        self._seek_target = None
        self._set_playing(False)

    def close(self):
        if self._loading is not None:
            self._loading.cancel()
            self._loading = None
        self._drop_player()

    def _need(self):
        if self.player is None:
            if self.state == "loading":
                self._say(translate("Transport", "音訊還在載入中。"), 3000)
            elif self.state == "missing":
                self._say(translate("Transport", "音檔遺失：請使用「檔案 ▸ 重新定位音訊…」重新指定。"), 4000)
            elif self.state == "no_output":
                self._say(translate("Transport", "無法開啟輸出裝置，因此無法播放。"), 4000)
            else:
                self._say(translate("Transport", "尚未載入音訊：用「檔案 ▸ 載入音訊…」（Ctrl+Shift+O）。"), 4000)
        return self.player

    def position_ms(self):
        if self.player is None:
            return 0.0
        pos = self.player.position()[0]
        # 跳轉送出後、聽到新位置之前，時鐘還是舊的位置：先回跳轉的目標（時鐘跟上了就不再需要）。
        # 播放中「跟上了」的範圍是目標＋送出之後實際過了多久（外加一點誤差）：主執行緒忙（Linux 測試環境的軟體繪製卡了近 3 秒）
        # 時第一次來問，時鐘早已走過去了；比這個範圍後面的是還沒跳之前的位置（往回跳一兩秒時）。超過 1 秒還沒跟上改信時鐘。
        if self._seek_target is not None:
            waited = time.monotonic() - self._seek_at
            # 停著時時鐘不會往前走：剛好在目標上才算
            ahead = 120 + waited * 1000 * self.rate if self.playing else 1
            if waited > SEEK_TRUST_S or self._seek_target - 1 <= pos <= self._seek_target + ahead:
                self._seek_target = None
            else:
                return self._seek_target
        return pos

    def _seek_player(self, ms):
        self._seek_target = float(ms)
        self._seek_at = time.monotonic()
        self.player.seek(ms)

    def _play(self):
        pos = self.position_ms()
        # 停在曲尾時從頭播（核心也一樣）
        self.start_ms = 0.0 if self.data is not None and pos >= self.data.duration_ms - 1 else pos
        self.player.play()
        self._timer.start()
        self._set_playing(True)

    def toggle(self):
        if self._need() is None:
            return
        if self.playing:
            self._stop_at = None
            self.player.pause()
            self._set_playing(False)
        else:
            start = self.preroll() if self.preroll is not None else None
            if start is not None:
                # 預捲不算跳轉（打點游標不動，tap-flow §2.1）
                self._seek_player(max(0.0, min(float(start), float(self.data.duration_ms))))
            self._play()
            if start is not None:
                self.start_ms = float(start)

    def stop(self):
        """停止：回到這次播放的起點（studio-ui §2.2）。"""
        if self._need() is None:
            return
        self.player.pause()
        self._seek_player(self.start_ms)
        self._set_playing(False)
        # 「停止回到起點」：收訊號的一方看得出來（打點模式之後的播放不再預捲）
        self.stopping = True
        try:
            self.jumped.emit(self.start_ms, False)
        finally:
            self.stopping = False

    def seek(self, ms, moves_cursor=True):
        if self._need() is None:
            return
        self._stop_at = None
        ms = max(0.0, min(float(ms), float(self.data.duration_ms)))
        self._seek_player(ms)
        if not self.playing:
            self.start_ms = ms
        self._update_time()
        self.jumped.emit(ms, moves_cursor)

    def audition(self, ms):
        """停著時試聽 `ms` 起的一小段（時間軸拖曳；tap-flow §3.3）：播放頭不動。"""
        if self.player is not None and not self.playing:
            self.player.audition(float(ms))

    def seek_or_mark(self, ms):
        """點時間尺或波形：跳到那裡（沒有音訊時不說明，免得點一下就跳訊息）。"""
        if self.player is not None:
            self.seek(ms)

    def play_from(self, ms):
        if self._need() is None:
            return
        self.seek(ms)
        if not self.playing:
            self._play()
            self.start_ms = float(ms)

    def set_to_playhead(self):
        """設為播放頭位置（studio-ui §2.2：取精確的播放頭位置、不扣校正）。"""
        if self._need() is None:
            return
        pos = round(self.position_ms())
        if self.editing is not None:
            self.editing.run(lambda s: s.set_time(pos))

    def retry(self):
        """音訊載入失敗後再試一次（studio-ui §1.7）。"""
        if self._loading is None and self.data is None:
            self.on_session()

    def step(self, delta):
        """倒退／前進：打點游標不跟著移（暫定，PV-2；tap-flow §2.1）——倒退多半是要重打游標那一站。"""
        if self._need() is None:
            return
        self.seek(self.position_ms() + delta, moves_cursor=False)

    def to_selection(self):
        if self._need() is None:
            return
        t = self.editing.station_time() if self.editing is not None else None
        if t is None:
            self._say(translate("Transport", "選取處沒有時間。"), 3000)
            return
        self.seek(t)

    def set_speed(self, v):
        v = max(MIN_SPEED, min(MAX_SPEED, float(v)))
        self.rate = v
        if self.player is not None:
            self.player.set_rate(v)
        self._sync_speed()

    def custom_speed(self):
        v, ok = QInputDialog.getDouble(
            self.win,
            translate("Transport", "自訂速度"),
            translate("Transport", "速度（{0}～{1}）：").format(speed_text(MIN_SPEED), speed_text(MAX_SPEED)),
            self.rate,
            MIN_SPEED,
            MAX_SPEED,
            2,
            step=0.05,
        )
        if ok:
            self.set_speed(round(v, 2))

    def step_speed(self, direction):
        steps = sorted(SPEEDS.values())
        if direction < 0:
            lower = [v for v in steps if v < self.rate - 1e-9]
            target = lower[-1] if lower else steps[0]
        else:
            higher = [v for v in steps if v > self.rate + 1e-9]
            target = higher[0] if higher else steps[-1]
        self.set_speed(target)
        self._say(translate("Transport", "速度 {0}").format(speed_text(target)), 2000)

    # A-B 循環：A、B 點取播放頭位置（segmentation-and-tap §4）

    def set_a(self, at=None):
        if self._need() is None:
            return
        self.loop_a = self.position_ms() if at is None else float(at)
        self.loop_line = None
        if self.loop_b is not None and self.loop_b <= self.loop_a:
            self.loop_b = None
            self.reg.action("play.loop.enable").setChecked(False)
        self._apply_loop()
        self._say(translate("Transport", "A 點：{0}").format(time_text(int(self.loop_a))), 3000)
        self._refresh()

    def set_b(self, at=None):
        if self._need() is None:
            return
        b = self.position_ms() if at is None else float(at)
        a = self.loop_a if self.loop_a is not None else 0.0
        if b <= a:
            self._say(translate("Transport", "B 點要在 A 點之後。"), 3000)
            return
        self.loop_a, self.loop_b = a, b
        self.loop_line = None
        # 設好 B 點就開始循環
        self.reg.action("play.loop.enable").setChecked(True)
        self._apply_loop()
        self._say(translate("Transport", "A-B 循環：{0}～{1}").format(time_text(int(a)), time_text(int(b))), 3000)
        self._refresh()

    def set_loop_enabled(self, on):
        if on and (self.loop_a is None or self.loop_b is None):
            self.reg.action("play.loop.enable").setChecked(False)
            self._say(translate("Transport", "先設定 A 點（{0}）與 B 點（{1}）。").format(self.first_key("play.loop.setA"), self.first_key("play.loop.setB")), 3000)
            return
        self._apply_loop()

    def loop_current_line(self):
        """循環目前行（tap-flow §2.4）：從行頭往前預捲，到行尾之後再加寬限時間；範圍在按 L 時決定。
        播放中而播放頭不在新範圍裡才跳到 A；沒在播放時只設定範圍。"""
        if self._need() is None:
            return
        dur = float(self.data.duration_ms)
        try:
            track, line, start, end = self.doc.session.line_loop_span(self.data.duration_ms)
        except karastella.EditRefused as e:
            why = e.args[0] if e.args else ""
            self._say(
                {
                    "no_selection": translate("Transport", "先選一行。"),
                    "before_first_line": translate("Transport", "此列位於第一行之前，沒有可循環的行。"),
                    "no_line_start": translate("Transport", "這一行的行頭尚無時間，無法循環。"),
                }.get(why, why),
                4000,
            )
            return
        a = max(0.0, start - self.preroll_s * 1000)
        b = dur if end is None else min(dur, end + self.grace_ms())
        if b <= a:
            self._say(translate("Transport", "這一行沒有可循環的長度。"), 4000)
            return
        self.loop_a, self.loop_b = a, b
        self.loop_line = (track, line, float(start))
        self.reg.action("play.loop.enable").setChecked(True)
        self._apply_loop()
        pos = self.position_ms()
        if self.playing and not (a <= pos <= b):
            self._seek_player(a)
            # 打點游標回到這一行的第一站（目標用行的開始：A 含預捲，照「之後的第一站」會落到上一行）
            self.jumped.emit(float(start), True)
        self._say(translate("Transport", "循環目前行：{0}～{1}").format(time_text(int(a)), time_text(int(b))), 3000)
        self._refresh()

    def _selection_span(self):
        """選取範圍的（開始, 結束）（有效時間；結束推不出來時到曲尾）；不能時在狀態列說明、回 None。"""
        try:
            start, end = self.doc.session.selection_span(self.data.duration_ms)
        except karastella.EditRefused as e:
            why = e.args[0] if e.args else ""
            self._say(
                {
                    "no_selection": translate("Transport", "先選一行或一段。"),
                    "no_line_start": translate("Transport", "選取範圍的開頭尚無時間，無法播放。"),
                }.get(why, why),
                4000,
            )
            return None
        return float(start), float(self.data.duration_ms if end is None else end)

    def play_selection(self):
        """播放選取範圍（studio-ui §2.2）：從選取的開始播到它的結束就停。"""
        if self._need() is None:
            return
        span = self._selection_span()
        if span is None:
            return
        a, b = span
        self.seek(a)
        self._stop_at = b
        if not self.playing:
            self._play()
            self.start_ms = a
        self._say(translate("Transport", "播放選取範圍：{0}～{1}").format(time_text(int(a)), time_text(int(b))), 3000)

    def loop_selection(self):
        """循環選取範圍：和循環目前行一樣往前預捲、到結束之後加寬限時間（PV-34）。"""
        if self._need() is None:
            return
        span = self._selection_span()
        if span is None:
            return
        dur = float(self.data.duration_ms)
        a = max(0.0, span[0] - self.preroll_s * 1000)
        b = min(dur, span[1] + self.grace_ms())
        if b <= a:
            self._say(translate("Transport", "選取範圍沒有可循環的長度。"), 4000)
            return
        self.loop_a, self.loop_b = a, b
        self.loop_line = None
        self.reg.action("play.loop.enable").setChecked(True)
        self._apply_loop()
        if self.playing and not (a <= self.position_ms() <= b):
            self._seek_player(a)
        self._say(translate("Transport", "循環選取範圍：{0}～{1}").format(time_text(int(a)), time_text(int(b))), 3000)
        self._refresh()

    def calibrate(self):
        from karastella_studio.calibration import open_dialog

        open_dialog(self.win, self, self.settings)

    def clear_loop(self):
        self.loop_a = self.loop_b = None
        self.loop_line = None
        self.reg.action("play.loop.enable").setChecked(False)
        self._apply_loop()
        self._refresh()

    def _apply_loop(self):
        if self.player is None:
            return
        on = self.reg.action("play.loop.enable").isChecked()
        self.player.set_loop((self.loop_a, self.loop_b) if on and self.loop_a is not None and self.loop_b is not None else None)

    def _gain(self):
        # 聽感上比較平均的曲線：音量的平方
        return 0.0 if self.muted else (self.volume / 100) ** 2

    def set_volume(self, v):
        self.volume = max(0, min(100, int(v)))
        if self.volume_slider.value() != self.volume:
            self.volume_slider.blockSignals(True)
            self.volume_slider.setValue(self.volume)
            self.volume_slider.blockSignals(False)
        if self.player is not None:
            self.player.set_gain(self._gain())

    def set_muted(self, on):
        self.muted = bool(on)
        if self.player is not None:
            self.player.set_gain(self._gain())

    # 輸出裝置（設定 audio.output_device；tech-stack §2）

    def _fill_devices(self, menu):
        menu.clear()
        group = QActionGroup(menu)
        group.setExclusive(True)
        try:
            devices = karastella.audio_devices()
        except karastella.AudioFailed:
            devices = []
        items = [(None, translate("Transport", "系統預設"))]
        for dev_id, name, is_default in devices:
            # 外部字串的 & 要寫成 &&（studio-ui §3.3）
            text = (name or dev_id).replace("&", "&&")
            if is_default:
                text = translate("Transport", "{0}（系統預設）").format(text)
            items.append((dev_id, text))
        for dev_id, text in items:
            a = menu.addAction(text)
            a.setCheckable(True)
            a.setChecked(dev_id == self.device)
            group.addAction(a)
            a.triggered.connect(lambda _=False, i=dev_id: self.choose_device(i))

    def _plays_on(self, dev_id):
        """現在的播放器是不是開在這個裝置上（None＝系統預設）。"""
        if dev_id is None:
            try:
                dev_id = next((i for i, _name, default in karastella.audio_devices() if default), None)
            except karastella.AudioFailed:
                return True
        return dev_id is None or self.player.device_id == dev_id

    def choose_device(self, dev_id):
        # 已經在這個裝置上播：不動。設定一樣、實際在別的裝置上（拔掉過、開不了）時要換過去
        changed = dev_id != self.device
        if not changed and (self.data is None or (self.player is not None and self._plays_on(dev_id))):
            return
        self.device = dev_id
        if self.settings is not None and changed:
            saved = self.settings.save({"audio.output_device": dev_id})
            if not saved.ok:
                self._say(code_text(saved.code, {}), 6000)
        if self.data is None:
            return
        pos, was_playing = self.position_ms(), self.playing
        data = self.data
        self._drop_player()
        self.state = "loading"
        self.failure = None
        self._refresh()

        def done(new):
            if self.data is not data:
                return
            self.data = new
            self._open_player(at_ms=pos, play=was_playing)
            # 換到沒校正過的裝置：先提示（studio-ui §2.2 輸出裝置 ▸、tap-flow §6）
            from karastella_studio.tapping import calibration_ms

            if self.player is not None and calibration_ms(self.settings, self.player.device_id) is None:
                self._say(translate("Tapping", "尚未校正此輸出裝置，打點可能有固定偏差（播放 ▸ 延遲校正…）。"), 6000)

        def failed(err):
            if self.data is not data:
                return
            self._open_player(at_ms=pos, play=False)

        # 取樣率不同時要重新轉換（幾秒，在背景；從原始的那一份轉）
        jobs.run(lambda: data.for_device(dev_id), done, failed)

    # ------------------------------------------------------------------ 事件

    def _tick(self):
        if self._notifier is None:
            # 沒有事件物件的平台：播放中順便取事件
            self._drain()
        else:
            self._update_time()

    def _drain(self):
        p = self.player
        if p is None:
            return
        for kind, ms in p.take_events():
            if kind == "started":
                self._timer.start()
                self._set_playing(True)
            elif kind in ("paused", "ended"):
                self._timer.stop()
                self._set_playing(False)
                # 事件比聽到早一個輸出延遲：聽到的位置停下之後再更新一次顯示
                QTimer.singleShot(150, self, self._update_time)
                if kind == "ended":
                    self._say(translate("Transport", "已到曲尾。"), 3000)
            elif kind == "wrapped":
                # 循環目前行繞回：打點游標回到那一行的第一站（寬限時間過後；tap-flow §2.4）。
                # 手動 A-B 繞回不移游標：常見的用法是停在同一個字上等它繞回來再按（暫定，PV-2）
                if self.loop_line is not None:
                    self.jumped.emit(self.loop_line[2], True)
                else:
                    self.jumped.emit(ms, False)
        reason = p.take_stopped()
        self._update_time()
        if reason is not None:
            self._external_stop(reason)

    def _external_stop(self, reason):
        """輸出流被外部停止（裝置拔除、串流錯誤、系統中斷；tap-flow §1.2）：寫明原因，改用系統預設的裝置、暫停在原位。"""
        pos = self.position_ms()
        self._say(code_text("audio.playback_stopped", {"reason": reason}), 8000)
        if self.logger is not None:
            self.logger.event("warning", "audio.playback_stopped", reason)
        self._drop_player()
        # 選的裝置拔掉了：開播放器時改用系統預設（設定不改，裝置插回來時照用）
        if self.data is not None:
            self._open_player(at_ms=pos, play=False)
