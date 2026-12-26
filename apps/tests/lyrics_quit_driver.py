"""桌面歌詞（視窗樣式）的各種結束方式（`test_lyrics_quit.py` 用子行程跑；不是測試檔本身）。

`python lyrics_quit_driver.py <方式> <設定資料夾> <結果.json>`，照 main 啟動，1 秒後：
- `button`：按視窗的關閉鈕（送 Windows 給關閉鈕的那個訊息），再從選單結束。
- `menu`：選單的「結束桌面歌詞」（系統匣與控制面板是同一個動作）。`tray`：按系統匣選單裡的那一項。
- `logoff`、`closeapp`（Windows）：登出、安裝程式關閉程式時系統送的兩個訊息；登出時系統問完就結束行程。
- `language`：介面語言改了，按「現在重新啟動」。
- `look`：什麼都不做，看有沒有顯示，然後結束行程。

單一執行個體換成「不搶」、全域熱鍵不登記、重新啟動只記下來不真的開。20 秒沒完成也寫結果並結束。
"""

import json
import os
import sys
from pathlib import Path

how, config, out = sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3])
ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [os.environ["KARASTELLA_SITE"], str(ROOT / "apps")]
result = {"how": how, "launched": 0}


def finish(code=0):
    out.write_text(json.dumps(result, ensure_ascii=False), encoding="utf-8")
    sys.stdout.flush()
    os._exit(code)


from karastella_lyrics import app as lyrics_app  # noqa: E402
from karastella_lyrics import hotkeys, welcome  # noqa: E402
from karastella_qt import instance  # noqa: E402
from PySide6.QtCore import QTimer  # noqa: E402
from PySide6.QtWidgets import QApplication, QMessageBox  # noqa: E402

instance.claim = lambda app, open_paths=(), wait_ms=2000, messages=None: instance.Claim(problem="test")
instance.launch = lambda *a, **k: result.__setitem__("launched", result["launched"] + 1)
hotkeys.DEFAULTS = {}
welcome.shown_before = lambda _s: True


def press_restart(box):
    box.show()
    next(b for b in box.buttons() if box.buttonRole(b) == QMessageBox.ButtonRole.AcceptRole).click()


QMessageBox.exec = press_restart
box = []


def end_session(lyr, flag):
    import ctypes

    send = ctypes.windll.user32.SendMessageW
    send.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_size_t, ctypes.c_ssize_t]
    hwnd = int(lyr.overlay.view.winId())
    result["agreed"] = send(hwnd, 0x0011, 0, flag)  # WM_QUERYENDSESSION
    send(hwnd, 0x0016, 1, flag)  # WM_ENDSESSION


def act():
    lyr = box[0]
    result.update(shown=lyr.overlay.visible, checked=lyr.reg.action("lyrics.visible").isChecked(), mode=lyr.overlay.mode)
    if how == "look":
        finish(0)
    elif how == "button":
        import ctypes

        ctypes.windll.user32.PostMessageW(ctypes.c_void_p(int(lyr.overlay.view.winId())), 0x0112, 0xF060, 0)  # WM_SYSCOMMAND、SC_CLOSE
        QTimer.singleShot(400, lambda: (result.update(after=lyr.overlay.visible), lyr.reg.action("lyrics.quit").trigger()))
    elif how == "menu":
        lyr.reg.action("lyrics.quit").trigger()
    elif how == "tray":
        next(a for a in lyr.l1.actions() if a is lyr.reg.action("lyrics.quit")).trigger()
    elif how == "logoff":
        end_session(lyr, -0x80000000)  # ENDSESSION_LOGOFF
        finish(4)
    elif how == "closeapp":
        end_session(lyr, 1)  # ENDSESSION_CLOSEAPP
    elif how == "language":
        lyr.settings.save({"general.ui_language": "ja" if lyr.language != "ja" else "en"})
        lyr.reload_settings("config")


start = lyrics_app.Lyrics.start


def started(self):
    box.append(self)
    start(self)
    QTimer.singleShot(1000, act)
    QTimer.singleShot(20_000, lambda: (result.setdefault("error", "timeout"), finish(9)))


lyrics_app.Lyrics.start = started
QApplication.setQuitOnLastWindowClosed(False)
code = lyrics_app.main([sys.argv[0]], config_dir=str(config))
finish(code)
