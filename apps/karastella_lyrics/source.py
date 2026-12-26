"""播放器來源：player-bridge 伺服器（Rust）交出的事件經事件物件回到主執行緒，再轉成 Qt 的訊號。
Linux 上另外讀桌面環境的播放器資訊（`follow_desktop`）。

解析、驗證、仲裁都在 Rust（`karastella.BridgeServer`）；這裡只收「作用來源」的曲目、狀態、位置、跳轉，以及來源清單、
外掛的記錄與被拒的原因。
"""

import json
import sys

import karastella
from PySide6.QtCore import QObject, QTimer, Signal


class Source(QObject):
    # 作用來源的曲目（now_playing 的欄位；same_track＝重連後的重送、不算換曲）
    track = Signal(dict)
    # 播放狀態（play、pause、stop）、它的時刻
    state = Signal(str, float)
    # 位置、它的時刻（外掛的單調時鐘）、播放器的速率（選填；None＝這一則沒帶）
    position = Signal(float, float, object)
    seek = Signal(float, float)
    # 來源清單（[{conn, pid, player, number, player_version, adapter_version, playing}]）、作用來源（conn 或 None）
    sources = Signal(list)
    active = Signal(object)
    # 換到的作用來源沒有曲目（或沒有作用來源）
    no_track = Signal()
    # 外掛的記錄（player, level, code, message）
    log = Signal(str, str, str, str)
    # 被拒（reason：version、busy、user；plugin_older）
    rejected = Signal(str, bool)
    disconnected = Signal(object, str)
    # Linux：桌面環境的播放器資訊讀得到（True）、讀不到（False；程式自己隔一段再試）；只在變的時候
    desktop = Signal(bool)

    def __init__(self, parent=None):
        super().__init__(parent)
        self.server = None
        self.list = []
        self.active_conn = None
        # 這次連過、現在沒連著的播放器：closed／lost／plugin_old／lyrics_old（設定的播放器頁）
        self.gone = {}
        self._notifier = None
        # Linux：（讀桌面環境的播放器資訊, 瀏覽器也跟）；還沒設過是 None
        self._desktop = None

    def start(self):
        """開始收；名稱被別的程式佔用時回 False（「通道被其他程式佔用」，lyrics-ui §5）。"""
        self.server = karastella.BridgeServer.start()
        if self.server is None:
            return False
        if sys.platform != "win32":
            from PySide6.QtCore import QSocketNotifier

            self._notifier = QSocketNotifier(self.server.event_handle, QSocketNotifier.Type.Read, self)
            self._notifier.activated.connect(lambda *_a: self.drain())
            return True
        import shiboken6
        from PySide6.QtCore import QWinEventNotifier

        handle = shiboken6.VoidPtr(self.server.event_handle)
        self._notifier = QWinEventNotifier(handle, self)
        # activated(HANDLE) 的參數 PySide6 轉不成 Python 物件：經零間隔的計時器回到 Python（同 karastella_qt.instance）
        self._kick = QTimer(self)
        self._kick.setSingleShot(True)
        self._kick.setInterval(0)
        self._kick.timeout.connect(self.drain)
        self._notifier.activated.connect(self._kick.start)
        self._notifier.setEnabled(True)
        return True

    def follow_desktop(self, on, browsers):
        """Linux：讀不讀桌面環境的播放器資訊、瀏覽器跟不跟；沒有變時不做事（重接會斷一下）。其他平台不做事。"""
        want = (bool(on), bool(browsers))
        if self.server is None or not hasattr(self.server, "follow_desktop") or want == self._desktop:
            return
        self._desktop = want
        self.server.follow_desktop(*want)

    def pin(self, player):
        """指定來源（`hello.player`；None＝自動）。"""
        if self.server is not None:
            self.server.pin(player)

    def drain(self):
        if self.server is None:
            return
        for line in self.server.take():
            try:
                e = json.loads(line)
            except ValueError:
                continue
            self._event(e)

    def _event(self, e):
        kind = e.get("type")
        if kind == "sources":
            self.list = list(e.get("sources") or [])
            for s in self.list:
                self.gone.pop(s.get("player"), None)
            self.sources.emit(self.list)
        elif kind == "active":
            self.active_conn = e.get("conn")
            self.active.emit(self.active_conn)
        elif kind == "no_track":
            self.no_track.emit()
        elif kind == "now_playing":
            self.track.emit(e)
        elif kind == "state":
            self.state.emit(str(e.get("state")), self._mono(e))
        elif kind == "position":
            rate = e.get("rate")
            rate = float(rate) if isinstance(rate, (int, float)) and not isinstance(rate, bool) else None
            self.position.emit(float(e["pos_ms"]), float(e["mono_clock_ms"]), rate)
        elif kind == "seek":
            self.seek.emit(float(e["pos_ms"]), self._mono(e))
        elif kind == "log":
            self.log.emit(str(e.get("player", "")), str(e.get("level", "")), str(e.get("code", "")), str(e.get("message", "")))
        elif kind == "rejected":
            if e.get("reason") == "version" and e.get("player"):
                self.gone[e["player"]] = "plugin_old" if e.get("plugin_older") else "lyrics_old"
            self.rejected.emit(str(e.get("reason")), bool(e.get("plugin_older")))
        elif kind == "disconnected":
            if e.get("player"):
                self.gone[e["player"]] = "closed" if e.get("reason") == "closed" else "lost"
            self.disconnected.emit(e.get("conn"), str(e.get("reason", "")))
        elif kind == "desktop":
            self.desktop.emit(bool(e.get("ok")))

    def outdated(self):
        """版本不符、現在還沒連上的播放器：{播放器: 外掛太舊（False＝桌面歌詞太舊）}。"""
        return {p: why == "plugin_old" for p, why in self.gone.items() if why in ("plugin_old", "lyrics_old")}

    @staticmethod
    def _mono(e):
        v = e.get("mono_clock_ms")
        return float(v) if v is not None else karastella.mono_ms()

    def close(self):
        if self._notifier is not None:
            self._notifier.setEnabled(False)
        if self.server is not None:
            self.server.close()
            self.server = None
