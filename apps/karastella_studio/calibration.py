"""延遲校正（播放 ▸ 延遲校正…；tap-flow §4）。

- 開啟時先停止歌曲播放（滴答聲要用同一個輸出裝置）。選輸出裝置（預設目前的）→ 開始 → 4 下預備拍＋16 下，
  跟著按 F 或 J → 算出校正量與抖動 → 套用／重測／取消。
- 收鍵條件和打點面相同：實體鍵位、輸入法關閉、忽略按住連發、量測期間 GC 凍結；按鍵的值是那一刻聽到的位置
  （核心先讀時鐘，`Player.heard_ms`）。只用聲音、不配畫面閃爍（畫面有自己的延遲）。
- 配對與判定在核心（`karastella.calibrate`）；結果依輸出裝置的 id 存在 `audio.calibration`。
- 這個平台分辨不出鍵盤，所以畫面寫明「換鍵盤也可能改變延遲」（tap-flow §4.3）。
- **手把的延遲校正**（quick-tap §3.2；給 `gamepad`）：同一套步驟，改收手把的打點按鍵；記的是比鍵盤多多少（量到的減掉這個輸出裝置
  用鍵盤校正的），存在 `tap.gamepad_calibration`。這個輸出裝置還沒用鍵盤校正過時算不出來。
"""

import datetime
import gc

import karastella
from karastella_qt.dialogs import Dialog
from karastella_qt.fieldnames import spoken
from karastella_qt.i18n import translate
from PySide6.QtCore import QEvent, Qt, QTimer
from PySide6.QtWidgets import QComboBox, QDialogButtonBox, QFrame, QLabel, QPushButton, QVBoxLayout

from karastella_studio.tapping import calibration_ms, is_tap_key

COUNT_IN = 4
COUNT = 16
INTERVAL_MS = 800
LEAD_MS = 1000
TAIL_MS = 1500
# 存幾筆（settings §8.8）
MAX_ENTRIES = 64


def result_text(r):
    """結果的說明（tap-flow §4.2）。"""
    off = r["offset_ms"]
    if r["verdict"] == "too_few":
        return translate("Calibration", "有效次數不足（{0} 次；漏按 {1}、多按 {2}）：請重測。").format(r["valid"], r["missed"], r["extra"])
    if r["verdict"] == "out_of_range":
        return translate("Calibration", "延遲可能超過 650 ms，無法準確量測：建議改用有線裝置後重新量測。")
    late = -off
    how = (
        translate("Calibration", "您平均比聲音晚 {0} ms 按下").format(f"{late:.0f}")
        if late >= 0
        else translate("Calibration", "您平均比聲音早 {0} ms 按下").format(f"{-late:.0f}")
    )
    text = translate("Calibration", "校正 {0} ms（{1}）、抖動 ±{2} ms（{3} 次）").format(f"{off:+.0f}".replace("-", "−"), how, f"{r['jitter_ms']:.0f}", r["valid"])
    if r["verdict"] == "jittery":
        text += "\n" + translate("Calibration", "抖動偏大，建議重測或改用有線裝置。")
    if r["range_signs"] == 1:
        text += "\n" + translate("Calibration", "有一個「可能超出量測範圍」的跡象（例如節拍停止後仍多按一次），請留意。")
    return text


class CalibrationDialog(Dialog):
    def __init__(self, win, transport, settings, interval_ms=INTERVAL_MS, gamepad=None):
        super().__init__(win)
        self.setObjectName("dialog.calibration")
        self.setWindowTitle(translate("Calibration", "延遲校正") if gamepad is None else translate("Calibration", "手把的延遲校正"))
        self.transport = transport
        self.settings = settings
        self.gamepad = gamepad
        # 按的是哪一種手把：（編號, 名稱）
        self.pad = None
        self.interval_ms = interval_ms
        self.player = None
        self.positions = []
        self.taps = []
        self.measured = None
        self.gain = 1.0
        self._frozen = False
        col = QVBoxLayout(self)
        intro = QLabel(
            translate(
                "Calibration",
                "按「開始」後，將先播放 4 下預備拍（低音，可跟著按，不計入），再播放 16 下（最後一下為重音）。每一下請在按鍵區按 F 或 J。\n"
                "更換耳機或喇叭（尤其是藍牙）後需重新測量；更換鍵盤也可能改變延遲。",
            )
            if gamepad is None
            else translate(
                "Calibration",
                "按「開始」後，將先播放 4 下預備拍（低音，可跟著按，不計入），再播放 16 下（最後一下為重音）。每一下請按手把的 {0}。"
                "\n請先以鍵盤完成此輸出裝置的延遲校正：此處記錄的是手把與鍵盤的差異，日後更換輸出裝置時不需重新測量手把。",
            ).format(self._pad_keys_text())
        )
        intro.setWordWrap(True)
        intro.setTextFormat(Qt.TextFormat.PlainText)
        col.addWidget(intro)
        self.device_box = QComboBox()
        self.device_box.setObjectName("calibration.device")
        self.device_box.setAccessibleName(spoken(translate("Options", "輸出裝置：")))
        self.device_box.addItem(translate("Calibration", "系統預設"), None)
        try:
            for dev_id, name, _default in karastella.audio_devices():
                self.device_box.addItem(name or dev_id, dev_id)
        except karastella.AudioFailed:
            pass
        i = self.device_box.findData(transport.device)
        self.device_box.setCurrentIndex(max(0, i))
        col.addWidget(self.device_box)
        self.area = QFrame()
        self.area.setObjectName("calibration.keys")
        self.area.setFrameShape(QFrame.Shape.StyledPanel)
        self.area.setFocusPolicy(Qt.FocusPolicy.StrongFocus)
        self.area.setAttribute(Qt.WidgetAttribute.WA_InputMethodEnabled, False)
        self.area.setMinimumHeight(80)
        area_col = QVBoxLayout(self.area)
        self.progress = QLabel(translate("Calibration", "按鍵區：按「開始」"))
        self.progress.setObjectName("calibration.progress")
        self.progress.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.progress.setTextFormat(Qt.TextFormat.PlainText)
        area_col.addWidget(self.progress)
        self.area.installEventFilter(self)
        col.addWidget(self.area)
        self.result_label = QLabel()
        self.result_label.setObjectName("calibration.result")
        self.result_label.setWordWrap(True)
        self.result_label.setTextFormat(Qt.TextFormat.PlainText)
        col.addWidget(self.result_label)
        buttons = QDialogButtonBox()
        self.start_button = QPushButton(translate("Calibration", "開始"))
        self.start_button.setObjectName("calibration.start")
        self.apply_button = QPushButton(translate("Calibration", "套用"))
        self.apply_button.setObjectName("calibration.apply")
        self.apply_button.setEnabled(False)
        buttons.addButton(self.start_button, QDialogButtonBox.ButtonRole.ActionRole)
        buttons.addButton(self.apply_button, QDialogButtonBox.ButtonRole.AcceptRole)
        buttons.addButton(QDialogButtonBox.StandardButton.Cancel)
        buttons.rejected.connect(self.reject)
        self.start_button.clicked.connect(self.start)
        self.apply_button.clicked.connect(self.apply)
        col.addWidget(buttons)
        self._timer = QTimer(self)
        self._timer.setInterval(50)
        self._timer.timeout.connect(self._tick)
        # 開啟時先停止歌曲播放（tap-flow §1.3）
        if transport.playing and transport.player is not None:
            transport.toggle()
        if gamepad is not None:
            gamepad.grab(self._pad_pressed)

    # ------------------------------------------------------------------ 量測

    def start(self):
        self._stop()
        device = self.device_box.currentData()
        try:
            data, self.positions = karastella.AudioData.click_track(COUNT_IN, COUNT, self.interval_ms, LEAD_MS, TAIL_MS, device)
            self.player = karastella.Player(data, device)
        except karastella.AudioFailed as e:
            self.result_label.setText(translate("Calibration", "無法開啟輸出裝置：{0}").format(e.args[2] if len(e.args) > 2 else str(e)))
            return
        self.player.set_gain(self.gain)
        self.taps = []
        self.measured = None
        self.apply_button.setEnabled(False)
        self.result_label.setText("")
        self.start_button.setText(translate("Calibration", "重測"))
        self.area.setFocus(Qt.FocusReason.OtherFocusReason)
        if not self._frozen:
            gc.freeze()
            gc.disable()
            self._frozen = True
        self.player.play()
        self._timer.start()

    def _pad_keys_text(self):
        from karastella_studio.gamepad import key_text

        return translate("Shortcuts", "、").join(key_text(kind, text) for _id, kind, text in self.gamepad.map.get("stamp", []))

    def _pad_pressed(self, key, at, pad):
        """手把按了一顆：是打點的按鍵就記下按下那一刻聽到的位置。"""
        if self.player is None or not self._timer.isActive() or key not in [k[0] for k in self.gamepad.map.get("stamp", [])]:
            return
        # 一次只量一種手把：這一輪第一下用的那一種，別種的不算（混在一起量出來的差哪一種都不對）
        if self.taps and self.pad is not None and self.pad[0] != pad:
            return
        ms = self.player.heard_ms(0.0, at=at)
        if ms is not None:
            self.taps.append(ms)
            self.pad = (pad, dict(self.gamepad.pads()).get(pad, ""))

    def eventFilter(self, obj, e):
        if obj is self.area and self.gamepad is None and e.type() == QEvent.Type.KeyPress and is_tap_key(e) and not e.isAutoRepeat():
            if self.player is not None and self._timer.isActive():
                # 第一個動作：讀聽到的位置（核心先讀時鐘）
                ms = self.player.heard_ms(0.0)
                if ms is not None:
                    self.taps.append(ms)
            return True
        return False

    def _tick(self):
        p = self.player
        if p is None:
            return
        pos, playing = p.position()
        done = sum(1 for x in self.positions if x <= pos)
        if done <= COUNT_IN:
            self.progress.setText(translate("Calibration", "預備拍 {0}／{1}").format(done, COUNT_IN))
        else:
            self.progress.setText(translate("Calibration", "第 {0}／{1} 下").format(done - COUNT_IN, COUNT))
        if not playing and pos >= p.duration_ms - 5:
            self.finish()

    def finish(self):
        self._timer.stop()
        self._thaw()
        self.player = None
        self.measured = karastella.calibrate(self.positions, COUNT_IN, self.taps)
        self.result_label.setText(result_text(self.measured))
        self.progress.setText(translate("Calibration", "量測完成"))
        ok = self.measured["verdict"] in ("ok", "jittery") and self.settings is not None
        if self.gamepad is not None and ok:
            diff = self.pad_diff()
            ok = diff is not None
            self.result_label.setText(
                self.result_label.text()
                + "\n"
                + (
                    translate("Calibration", "手把與鍵盤相差 {0} ms。").format(f"{diff:+.0f}".replace("-", "−"))
                    if ok
                    else translate("Calibration", "此輸出裝置尚未以鍵盤校正，無法計算手把與鍵盤的差異。請先完成「播放 ▸ 延遲校正…」。")
                )
            )
        self.apply_button.setEnabled(ok)

    def pad_diff(self):
        """手把的校正量比鍵盤多多少（毫秒）；這個輸出裝置還沒用鍵盤校正過時 None。"""
        base = calibration_ms(self.settings, self.device_id())
        return None if base is None else self.measured["offset_ms"] - base

    def _stop(self):
        self._timer.stop()
        self.player = None
        self._thaw()

    def _thaw(self):
        if self._frozen:
            gc.unfreeze()
            gc.enable()
            self._frozen = False

    # ------------------------------------------------------------------ 套用

    def device_id(self):
        """存結果用的裝置 id：選的裝置；系統預設時是現在的預設裝置的 id。"""
        dev = self.device_box.currentData()
        if dev is not None:
            return dev
        try:
            return next((d for d, _n, is_default in karastella.audio_devices() if is_default), None)
        except karastella.AudioFailed:
            return None

    def apply(self):
        r, dev = self.measured, self.device_id()
        if r is None or dev is None or self.settings is None:
            return
        if self.gamepad is not None:
            from karastella_studio.gamepad import save_offset

            saved = save_offset(self.settings, *(self.pad or ("", "")), self.pad_diff() or 0.0, r["jitter_ms"])
            if not saved.ok:
                self.result_label.setText(translate("Calibration", "存不進設定：{0}").format(saved.code))
                return
            self.accept()
            return
        entries = [e for e in (self.settings.load().get("audio.calibration") or []) if isinstance(e, dict) and e.get("device") != dev]
        entries.append(
            {
                "device": dev,
                "offset_ms": round(r["offset_ms"], 1),
                "jitter_ms": round(r["jitter_ms"], 1),
                "keyboard": "",
                "date": datetime.date.today().isoformat(),
            }
        )
        saved = self.settings.save({"audio.calibration": entries[-MAX_ENTRIES:]})
        if not saved.ok:
            self.result_label.setText(translate("Calibration", "存不進設定：{0}").format(saved.code))
            return
        self.accept()

    def done(self, code):
        self._stop()
        if self.gamepad is not None:
            self.gamepad.grab(None)
        super().done(code)


def open_dialog(win, transport, settings, gamepad=None):
    """`gamepad`：校正的是手把（quick-tap §3.2）。"""
    dlg = CalibrationDialog(win, transport, settings, gamepad=gamepad)
    dlg.exec()
    if gamepad is not None:
        gamepad.reload()
        return dlg
    tapping = getattr(win, "tapping", None)
    if tapping is not None:
        tapping.forget_calibration()
    transport._refresh()
    return dlg


def device_text(settings, player):
    """狀態列的裝置欄：「裝置名稱（校正 −42 ms）」或「（未校正）」（studio-ui §1.6）。"""
    cal = calibration_ms(settings, player.device_id)
    if cal is None:
        return translate("Transport", "{0}（未校正）").format(player.device_name)
    return translate("Calibration", "{0}（校正 {1} ms）").format(player.device_name, f"{cal:+.0f}".replace("-", "−"))
