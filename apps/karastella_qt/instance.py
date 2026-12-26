"""單一執行個體與兩個程式之間的訊息。

啟動時先 `claim`：搶到就是唯一的那一個（之後才檢查「執行中」記號，design/dialogs §3.2 的啟動順序）；
搶不到就把要求（切到前景、開檔、開設定…）交給已經在執行的那一個，呼叫端結束。收到的要求經 QWinEventNotifier
在主執行緒處理，不另開 Python 執行緒。

訊息（核心 `instance.rs` 驗證格式）：`activate`、`open`（path、audio?）、`import_embedded`（audio）、
`open_options`（page）、`open_settings`（page?）、`settings_changed`（what）。`deliver` 送給對方；對方沒在執行時，
只有你操作觸發的訊息才啟動它（`launch_args` 不是 None），`settings_changed` 一律略過。
"""

import json
import os
import sys
from dataclasses import dataclass
from pathlib import Path

import karastella

APPS = ("studio", "lyrics")
# 啟動對方用的入口（開發版：同一個 Python 環境跑 apps/run_<程式>.py）
ENTRY = {app: Path(__file__).resolve().parents[1] / f"run_{app}.py" for app in APPS}
# 發行資料夾：對方的啟動程式（`release.launchers`；`release.start` 填）。
# 有填就改呼叫它——才會走同一套清環境、`-I -B`、工作列 ID；空的＝開發版
LAUNCHER = {}
# 只屬於自己、不傳給對方的環境變數（lyrics-ui §6：GNOME 相容模式下桌面歌詞自己設的）
OWN_ENV = ("QT_QPA_PLATFORM",)
# 程式設定資料夾（兩個程式啟動時填）：沒有通道的平台用裡面的「執行中」記號判斷對方在不在（PV-125）
CONFIG_DIR = None
# 沒有通道、對方又已經開著：沒辦法把要求交給它（呼叫端照這個寫明）
RUNNING_NO_CHANNEL = "running_no_channel"


@dataclass
class Claim:
    # 搶到的伺服器；None＝沒有單一執行個體（交出去了，或這個平台還沒做）
    server: object = None
    # 已經把要求交給在執行的那一個：呼叫端應該結束
    handed_off: bool = False
    # 沒辦法做單一執行個體的原因（照常執行，只是不保證只有一個）：not_ours、os、unsupported
    problem: str = ""


def claim(app, open_paths=(), wait_ms=2000, messages=None):
    """`messages`：搶不到時要交出去的 [(kind, {欄位})]；沒給時照 open_paths（每個一則 open）或 activate。"""
    if sys.platform != "win32":
        # macOS、Linux 還沒有這條通道
        return Claim(problem="unsupported")
    if messages is None:
        messages = [("open", {"path": os.path.abspath(p)}) for p in open_paths] or [("activate", {})]
    for _ in range(2):
        server = karastella.InstanceServer.start(app)
        if server is not None:
            return Claim(server=server)
        try:
            for kind, fields in messages:
                karastella.instance_send(app, kind, wait_ms=wait_ms, **fields)
            return Claim(handed_off=True)
        except OSError as e:
            why = e.args[0] if e.args else "os"
            if why != "no_server":
                # 名稱被別的程式佔走，或通道出錯：照常執行，不送東西給不認得的對象
                return Claim(problem=str(why))
            # 剛好那一個結束了：再搶一次
    return Claim(problem="os")


def send(app, kind, wait_ms=2000, **fields):
    """送一則給在執行的那一個：回 "sent"、"no_server"、"not_ours"、"os"、"unsupported"、"invalid"。"""
    if sys.platform != "win32":
        return "unsupported"
    try:
        karastella.instance_send(app, kind, wait_ms=wait_ms, **fields)
        return "sent"
    except ValueError:
        return "invalid"
    except OSError as e:
        return str(e.args[0]) if e.args else "os"


def launch_command(app, args):
    """啟動對方的命令列（不經 PATH、不經殼層）：正式版是對方的啟動程式＋參數；開發版是同一個 Python 與直譯器參數＋
    對方的入口＋參數。"""
    if app in LAUNCHER:
        return [str(LAUNCHER[app]), *args]
    base = list(getattr(sys, "orig_argv", [sys.executable]))
    cmd = [base[0]]
    rest = base[1:]
    i = 0
    while i < len(rest) and rest[i].startswith("-") and rest[i] not in ("-c", "-m"):
        cmd.append(rest[i])
        if rest[i] in ("-X", "-W") and i + 1 < len(rest):
            cmd.append(rest[i + 1])
            i += 1
        i += 1
    return [*cmd, str(ENTRY[app]), *args]


def launch(app, args, popen=None):
    """啟動對方（背景；工作資料夾是程式資料夾、清掉只屬於自己的環境變數）。回 "launched" 或 "failed:<原因>"。"""
    import subprocess

    target = Path(LAUNCHER[app]) if app in LAUNCHER else ENTRY[app]
    if not target.is_file():
        return "failed:no_entry"
    cwd = target.parent if app in LAUNCHER else ENTRY[app].parents[1]
    env = {k: v for k, v in os.environ.items() if k not in OWN_ENV}
    try:
        (popen or subprocess.Popen)(launch_command(app, args), cwd=str(cwd), env=env, close_fds=True)
    except OSError as e:
        return f"failed:{e.errno}"
    return "launched"


def other_running(app, config_dir=None):
    """沒有通道的平台（macOS、Linux，PV-125）：照設定資料夾的「執行中」記號 `running-<程式>.json`（dialogs §3.2）
    判斷對方是不是開著。記號在、而且記的行程還在才算；讀不到、壞掉、行程不在都算沒開。
    只在 Windows 以外用（Windows 有通道；而且 Windows 的 `os.kill` 會結束行程，不能拿來探測）。"""
    if sys.platform == "win32":
        return False
    d = config_dir if config_dir is not None else CONFIG_DIR
    if d is None:
        return False
    try:
        pid = int(json.loads((Path(d) / f"running-{app}.json").read_text(encoding="utf-8"))["pid"])
    except (OSError, ValueError, KeyError, TypeError):
        return False
    if pid <= 0 or pid == os.getpid():
        return False
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    except OSError:
        return False
    return True


def deliver(app, kind, launch_args=None, **fields):
    """送給對方；對方沒在執行而且 `launch_args` 不是 None 時啟動它（要求放在命令列參數，由對方啟動後自己處理）。

    沒有通道的平台（`send` 回 "unsupported"，macOS、Linux；PV-125）：要啟動的照「執行中」記號判斷——對方沒開就直接啟動，
    已經開著就回 `RUNNING_NO_CHANNEL`（不再開第二個）；不必啟動的（例：settings_changed）略過。"""
    r = send(app, kind, **fields)
    if r == "unsupported":
        if launch_args is None:
            return "skipped"
        if other_running(app):
            return RUNNING_NO_CHANNEL
        return launch(app, list(launch_args))
    if r == "no_server" and launch_args is not None:
        return launch(app, list(launch_args))
    if r == "no_server":
        return "skipped"
    return r


class Listener:
    """把伺服器收到的要求接到 Qt 的主執行緒。`handlers`：{kind: fn(a, b)}（a、b 見 `karastella.InstanceServer.take`）；
    舊的寫法 `on_activate`、`on_open(path)` 照樣可用。"""

    def __init__(self, server, on_activate=None, on_open=None, parent=None, handlers=None):
        import shiboken6
        from PySide6.QtCore import QTimer, QWinEventNotifier

        self._server = server
        self.handlers = dict(handlers or {})
        if on_activate is not None:
            self.handlers.setdefault("activate", lambda _a, _b: on_activate())
        if on_open is not None:
            self.handlers.setdefault("open", lambda a, _b: on_open(a))
        # PySide6 的 HANDLE 要包成 VoidPtr（直接給整數會被拒）
        handle = shiboken6.VoidPtr(server.event_handle)
        self._notifier = QWinEventNotifier(handle) if parent is None else QWinEventNotifier(handle, parent)
        # activated(HANDLE) 的參數 PySide6 轉不成 Python 物件：接到 C++ 的 QTimer.start（不轉參數），
        # 再由零間隔的單次計時器回到 Python
        self._kick = QTimer(parent)
        self._kick.setSingleShot(True)
        self._kick.setInterval(0)
        self._kick.timeout.connect(self._drain)
        self._notifier.activated.connect(self._kick.start)
        self._notifier.setEnabled(True)

    def _drain(self):
        for kind, a, b in self._server.take():
            fn = self.handlers.get(kind)
            if fn is not None:
                fn(a, b)

    def close(self):
        self._notifier.setEnabled(False)
        self._kick.stop()
        self._server.close()
