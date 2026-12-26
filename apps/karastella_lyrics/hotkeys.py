"""全域熱鍵（design/lyrics-ui §3.5）。

- 項目名稱與 L1 相同：顯示桌面歌詞、互動模式、時間微調 +10 ms／−10 ms／歸零；**預設不指派**。
- 設定 `[overlay.hotkeys]`：名稱 → Qt 的 PortableText 按鍵序列字串（例：`"Ctrl+Alt+L"`）。
- 註冊經核心的平台薄層（`karastella.HotkeyServer`：一條專用執行緒的 `RegisterHotKey`）；按下時事件被設起來，
  `QWinEventNotifier` 叫醒主執行緒取出（不輪詢）。結果：`ok`、`taken`（被其他程式佔用）、`invalid`（這個按鍵不能當熱鍵）、
  `failed:<錯誤碼>`、`unsupported`（這個平台還不支援）、`none`（沒指派）。
"""

import sys

from PySide6.QtCore import QObject, QTimer, Signal

NAMES = ("visible", "interactive", "adjust_plus10", "adjust_minus10", "adjust_reset", "align", "menu")
# 預設指派的（叫出桌面歌詞選單——檔案總管當掉、系統匣圖示不見時的退路；PV-173）。設定裡寫空字串＝你明確不要
DEFAULTS = {"menu": "Ctrl+Alt+Shift+L"}


def effective(mapping):
    """{名稱: 按鍵字串或 None}：設定裡沒有這個鍵時用預設，空字串＝不指派。"""
    mapping = mapping if isinstance(mapping, dict) else {}
    out = {}
    for name in NAMES:
        v = mapping[name] if name in mapping else DEFAULTS.get(name)
        out[name] = v if isinstance(v, str) and v.strip() else None
    return out


class Hotkeys(QObject):
    pressed = Signal(str)

    def __init__(self, parent=None):
        super().__init__(parent)
        self.server = None
        self.status = {n: "none" for n in NAMES}
        self._notifier = None
        if sys.platform != "win32":
            return
        import karastella

        try:
            self.server = karastella.HotkeyServer.start()
        except OSError:
            self.server = None
            return
        import shiboken6
        from PySide6.QtCore import QWinEventNotifier

        self._notifier = QWinEventNotifier(shiboken6.VoidPtr(self.server.event_handle), self)
        # activated(HANDLE) 的參數 PySide6 轉不成 Python 物件：經零間隔的計時器回到 Python（同 source.py）
        self._kick = QTimer(self)
        self._kick.setSingleShot(True)
        self._kick.setInterval(0)
        self._kick.timeout.connect(self.drain)
        self._notifier.activated.connect(self._kick.start)
        self._notifier.setEnabled(True)

    def apply(self, mapping):
        """照 {名稱: 按鍵字串或 None} 註冊；回 {名稱: 結果}。"""
        mapping = effective(mapping)
        for i, name in enumerate(NAMES):
            text = mapping.get(name)
            if not isinstance(text, str) or not text.strip():
                if self.server is not None:
                    self.server.unregister(i)
                self.status[name] = "none"
            elif self.server is None:
                self.status[name] = "unsupported"
            else:
                self.status[name] = self.server.register(i, text.strip())
        return dict(self.status)

    def drain(self):
        if self.server is None:
            return
        for i in self.server.take():
            if 0 <= i < len(NAMES):
                self.pressed.emit(NAMES[i])

    def close(self):
        if self._notifier is not None:
            self._notifier.setEnabled(False)
        if self.server is not None:
            self.server.close()
            self.server = None
