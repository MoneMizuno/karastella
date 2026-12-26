"""改了介面語言之後的重新啟動（dialogs §9；PV-81）：關掉選項對話框之後才問；選「現在重新啟動」就照平常的流程結束
（有未存變更先問），結束之後用同一個 Python 與同樣的參數重開、帶著目前的檔。這裡不真的重開（換掉 Popen）。"""

import sys

from karastella_studio import app as studio_app
from karastella_studio.app import build_main_window
from PySide6.QtWidgets import QMessageBox


def test_relaunch_keeps_the_interpreter_flags_and_replaces_the_files(monkeypatch):
    calls = []
    monkeypatch.setattr(sys, "orig_argv", [r"C:\py\python.exe", "-I", "-B", "-X", "utf8", r"apps\run_studio.py", r"D:\old.lrc"])
    monkeypatch.setattr("subprocess.Popen", lambda args, **kw: calls.append(args))
    studio_app.relaunch([r"D:\w\new.ktnproj"])
    assert calls == [[r"C:\py\python.exe", "-I", "-B", "-X", "utf8", r"apps\run_studio.py", r"D:\w\new.ktnproj"]]
    calls.clear()
    studio_app.relaunch([])
    assert calls == [[r"C:\py\python.exe", "-I", "-B", "-X", "utf8", r"apps\run_studio.py"]]


def test_changing_the_language_offers_a_restart_after_the_dialog_closes(qtbot, language, tmp_path, monkeypatch):
    from karastella_qt.settings import Settings

    language("zh-Hant-TW")
    settings = Settings(tmp_path / "config")
    win = build_main_window(tmp_path / "config", settings=settings)
    qtbot.addWidget(win)
    asked = []
    monkeypatch.setattr(studio_app, "offer_restart", lambda w: asked.append(w))
    opts = win.options
    # 對話框裡按了確定：寫進設定（這裡直接呼叫寫入，代替真的對話框）
    monkeypatch.setattr(type(opts), "run", staticmethod(lambda d: opts.write({"general.ui_language": "en"})))
    opts.open()
    assert asked == [win]
    assert settings.load().get("general.ui_language") == "en"
    # 沒改語言：不問
    asked.clear()
    monkeypatch.setattr(type(opts), "run", staticmethod(lambda d: opts.write({"general.autosave_minutes": 5})))
    opts.open()
    assert asked == []


def test_restart_now_closes_the_window_and_cancel_keeps_it(qtbot, language, tmp_path, monkeypatch):
    language("zh-Hant-TW")
    win = build_main_window(tmp_path / "config")
    qtbot.addWidget(win)
    win.show()
    # 問句的「現在重新啟動」是預設按鈕：換掉 exec，直接當作按了它
    monkeypatch.setattr(QMessageBox, "exec", lambda self: 0)
    monkeypatch.setattr(QMessageBox, "clickedButton", lambda self: self.defaultButton())
    # 有未存變更、你在詢問裡按了取消：不關、不重開
    monkeypatch.setattr(win.document, "confirm_unsaved", lambda: False)
    assert studio_app.offer_restart(win) is False
    assert win.isVisible() and not win.restart_requested
    # 沒有未存變更：關掉、記下要重開
    monkeypatch.setattr(win.document, "confirm_unsaved", lambda: True)
    assert studio_app.offer_restart(win) is True
    assert win.restart_requested and not win.isVisible()
