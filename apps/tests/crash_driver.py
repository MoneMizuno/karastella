"""崩潰後復原的端對端驅動程式（`test_crash_recovery.py` 用子行程跑；不是測試檔本身）。

`python crash_driver.py <階段> <資料夾> <結果.json> [歌詞檔]`，階段：
- `crash`：照 main 啟動 Studio、開歌詞檔、改一下、寫自動存檔，等檔出現後 `os._exit(3)`（不收尾＝當機，
  「執行中」記號留著）。
- `logoff`（Windows）：和 `crash` 一樣改一下，再把登出、關機時系統送的兩個訊息送給自己的視窗，然後 `os._exit(4)`
  （系統問完就結束行程，不等程式收尾）。`logoff-clean`：沒有未存的變更。`logoff-busy`：打點中、對話框開著、背景正在寫
  比較舊的一份。`logoff-saved`：背景正在寫的時候存了專案、又改了，才登出。`logoff-nowhere`：自動存檔的資料夾寫不進去。`stay`：只問、最後沒有登出（別的程式擋下來），接著再改、
  再寫一次自動存檔，然後正常結束。`closeapp`：安裝程式關閉程式（同樣的訊息），等程式自己結束。
- `recover`：再啟動；記下復原清單（上次沒正常結束？有幾項？）、按「復原」，記下復原後的文件，然後正常結束
  （有未存變更時回「不儲存」）。
- `clean`：再啟動；記下這次有沒有清單、上次是不是正常結束，然後正常結束。

單一執行個體換成「不搶」（不會把要求交給你正在用的 Studio）；模態的 QMessageBox 一律當失敗寫進結果並結束，
不會停在畫面上。整個階段 30 秒沒完成也寫結果並結束。
"""

import json
import os
import sys
from pathlib import Path

phase, folder, out = sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3])
lyric = sys.argv[4] if len(sys.argv) > 4 else None
ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [os.environ["KARASTELLA_SITE"], str(ROOT / "apps")]

result = {"phase": phase}


def finish(code=0):
    out.write_text(json.dumps(result, ensure_ascii=False), encoding="utf-8")
    sys.stdout.flush()
    os._exit(code)


from karastella_qt import instance  # noqa: E402

instance.claim = lambda app, open_paths=(), wait_ms=2000, messages=None: instance.Claim(problem="test")

from PySide6.QtCore import QTimer  # noqa: E402
from PySide6.QtWidgets import QApplication, QMessageBox  # noqa: E402


def no_modal(name):
    def fail(_parent, title, text, *a, **k):
        result["error"] = f"modal QMessageBox.{name}: {title}: {text}"
        finish(8)

    return staticmethod(fail)


for _n in ("warning", "information", "critical", "question"):
    setattr(QMessageBox, _n, no_modal(_n))

from karastella_studio import app as studio_app  # noqa: E402
from karastella_studio import autosave, document  # noqa: E402

result["asked"] = 0


def discard(_win, _name):
    result["asked"] += 1
    return "discard"


document.ask_unsaved = discard
built = {}
_build = studio_app.build_main_window


def build(*a, **k):
    win = _build(*a, **k)
    built["win"] = win
    QTimer.singleShot(30_000, lambda: (result.setdefault("error", "timeout"), finish(9)))
    return win


studio_app.build_main_window = build


def poll(cond, then, every=50):
    def step():
        if cond():
            then()
        else:
            QTimer.singleShot(every, step)

    QTimer.singleShot(every, step)


def autosaves():
    d = folder / "work" / "autosave"
    return sorted(p.name for p in d.glob("*.kstproj")) if d.is_dir() else []


LEAVING = ("logoff", "logoff-clean", "logoff-busy", "logoff-saved", "logoff-nowhere", "stay", "closeapp")
if phase in LEAVING:
    # 有真的視窗才收得到訊息，但不出現在畫面上、不搶前景
    from PySide6.QtCore import Qt

    _show = build

    def hidden(*a, **k):
        win = _show(*a, **k)
        win.setAttribute(Qt.WidgetAttribute.WA_DontShowOnScreen)
        return win

    studio_app.build_main_window = hidden

if phase == "crash" or phase in LEAVING:

    def edit():
        win = built["win"]
        s = win.document.session
        track, line, _ = s.move_selection("down")["selection"]
        s.select(track, line, "head")
        win.editing.run(lambda s: s.nudge(10))
        result["dirty"] = s.dirty
        win.autosave.tick()
        poll(lambda: autosaves(), crash if phase == "crash" else logoff)

    def slow_write(auto):
        """背景自動存檔要等 0.4 秒才真的寫：回來時還在寫目前這一版。"""
        import threading
        import time
        import types

        real, begun = autosave.jobs, threading.Event()

        def run(work, done, failed):
            real.run(lambda: (begun.set(), time.sleep(0.4), work())[2], done, failed)

        autosave.jobs = types.SimpleNamespace(run=run)
        auto.tick()
        autosave.jobs = real
        result["writing"] = begun.wait(5) and auto._writing

    def head():
        """自動存檔裡第一句的開始（毫秒）；剛好一份時才讀。"""
        import karastella

        got = autosaves()
        if len(got) != 1:
            return None
        work = folder / "work"
        return karastella.Session.open(str(work / "autosave" / got[0]), workdir=str(work)).rows(0, 1)[0][5]

    def logoff():
        import ctypes
        from ctypes import wintypes

        win = built["win"]
        auto, s = win.autosave, win.document.session
        work = folder / "work" / "autosave"
        if phase == "logoff-clean":
            while s.undo() is not None:
                pass
            auto.tick()
        else:
            # 自動存檔之後又改了：登出時要是最新的
            win.editing.run(lambda s: s.nudge(10))
        if phase in ("logoff-busy", "logoff-saved"):
            slow_write(auto)
            if phase == "logoff-saved":
                result["saved"] = win.document._save_to(folder / "work" / "song.kstproj")
            win.editing.run(lambda s: s.nudge(10))
            result["still_writing"] = auto._writing
        if phase == "logoff-busy":
            from PySide6.QtWidgets import QDialog

            built["dialog"] = d = QDialog(win)
            d.setModal(True)
            d.setAttribute(Qt.WidgetAttribute.WA_DontShowOnScreen)
            d.show()
            result["modal"] = QApplication.activeModalWidget() is d
            win.tapping.state = "live"
        if phase == "logoff-nowhere":
            # 資料夾換成一個檔：寫不進去；先前寫的那一份移到旁邊，之後看它有沒有被刪
            karastella_write_fails(auto)
        send = ctypes.windll.user32.SendMessageW
        send.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
        # ENDSESSION_CLOSEAPP、ENDSESSION_LOGOFF
        hwnd, how = int(win.winId()), 1 if phase == "closeapp" else ctypes.c_int32(0x80000000).value
        result["agreed"] = send(hwnd, 0x0011, 0, how)  # WM_QUERYENDSESSION
        if phase == "logoff-saved":
            # 結束之前，先前那一次寫入的回報才送到
            while auto._writing:
                QApplication.processEvents()
        send(hwnd, 0x0016, int(phase != "stay"), how)  # WM_ENDSESSION
        if phase == "logoff-busy":
            # 舊的那一次寫入就算晚一步寫完，也不可以蓋掉登出時寫的
            from PySide6.QtCore import QThreadPool

            QThreadPool.globalInstance().waitForDone(5000)
        result["autosaves"] = autosaves()
        result["leftover"] = sorted(p.name for p in work.iterdir()) if work.is_dir() else []
        result["running_marker"] = (folder / "config" / "running-studio.json").exists()
        if phase.startswith("logoff"):
            finish(4)
        if phase == "stay":
            win.editing.run(lambda s: s.nudge(10))
            auto.tick()
            poll(lambda: not auto._writing, lambda: (result.update(stayed=autosaves(), stayed_head=head()), win.close(), QApplication.instance().quit()))

    def karastella_write_fails(auto):
        class Snap:
            @staticmethod
            def write(*_a, **_k):
                import karastella

                raise karastella.SaveFailed("io.disk_full", "", "test")

        class Doc:
            def __init__(self, doc):
                self._doc = doc

            def __getattr__(self, name):
                return getattr(self._doc, name)

            @property
            def session(self):
                s = self._doc.session
                return type("S", (), {"__getattr__": lambda _x, n: (lambda *_a: Snap) if n == "autosave_snapshot" else getattr(s, n)})()

        auto.doc = Doc(auto.doc)

    def crash():
        result["autosaves"] = autosaves()
        finish(3)

    def started():
        poll(lambda: "win" in built and built["win"].document.session.path is not None and not built["win"].document.busy, edit)

    _offer = autosave.offer

    def offer(win, settings, crashed, run=None, ask=autosave.ask_discard):
        result["offered"] = crashed
        r = _offer(win, settings, crashed, run=lambda d: None, ask=ask)
        started()
        return r

    autosave.offer = offer

elif phase in ("recover", "clean"):
    _offer = autosave.offer

    def offer(win, settings, crashed, run=None, ask=autosave.ask_discard):
        result["crashed"] = crashed
        result["listed"] = []

        def pick(dlg):
            result["listed"] = [e.name for e in dlg.entries]
            if phase == "recover" and dlg.entries:
                dlg.tree.setCurrentItem(dlg.tree.topLevelItem(0))
                dlg._recover()

        r = _offer(win, settings, crashed, run=pick, ask=ask)
        if phase == "recover":
            poll(lambda: not win.document.busy and win.document.session.path is not None, done)
        else:
            QTimer.singleShot(200, done)
        return r

    def done():
        win = built["win"]
        s = win.document.session
        result["path"] = None if s.path is None else Path(s.path).name
        result["dirty"] = s.dirty
        result["autosaves_before_quit"] = autosaves()
        win.close()
        QApplication.instance().quit()

    autosave.offer = offer

code = studio_app.main(
    [sys.argv[0]] + ([lyric] if lyric else []),
    config_dir=folder / "config",
    i18n_dir=os.environ.get("KARASTELLA_I18N"),
)
result["exit"] = code
result["autosaves_after"] = autosaves()
result["running_marker"] = (folder / "config" / "running-studio.json").exists()
finish(0)
