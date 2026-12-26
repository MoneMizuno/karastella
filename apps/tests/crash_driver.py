"""崩潰後復原的端對端驅動程式（`test_crash_recovery.py` 用子行程跑；不是測試檔本身）。

`python crash_driver.py <階段> <資料夾> <結果.json> [歌詞檔]`，階段：
- `crash`：照 main 啟動 Studio、開歌詞檔、改一下、寫自動存檔，等檔出現後 `os._exit(3)`（不收尾＝當機，
  「執行中」記號留著）。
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

document.ask_unsaved = lambda win, name: "discard"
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


if phase == "crash":

    def edit():
        win = built["win"]
        s = win.document.session
        track, line, _ = s.move_selection("down")["selection"]
        s.select(track, line, "head")
        win.editing.run(lambda s: s.nudge(10))
        result["dirty"] = s.dirty
        win.autosave.tick()
        poll(lambda: autosaves(), crash)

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
