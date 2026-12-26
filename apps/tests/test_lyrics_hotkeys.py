"""全域熱鍵（design/lyrics-ui §3.5；PV-87）：設定裡的組合會註冊、按下時做 L1 的同名動作、被佔用時寫明、設定畫面錄好就註冊、
取消時還原。只用很少人用的 Ctrl+Alt+Shift+F2x；按下用 `simulate`（只投給自己的執行緒，不送任何輸入給別的程式）。"""

import sys

import pytest

pytestmark = pytest.mark.skipif(sys.platform != "win32", reason="RegisterHotKey（Windows）")


@pytest.fixture
def lyr(qapp, tmp_path):
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings

    settings = Settings(tmp_path / "config")
    made = []

    def make():
        x = Lyrics(settings, None, None, tmp_path / "config", workdir=None, tray=False)
        made.append(x)
        return x

    yield settings, make
    for x in made:
        dlg = getattr(x, "settings_dialog", None)
        if dlg is not None and dlg.isVisible():
            dlg.reject()
        x.close()


def press(qtbot, lyr, name):
    from karastella_lyrics.hotkeys import NAMES

    lyr.hotkeys.server.simulate(NAMES.index(name))
    qtbot.wait(100)


def test_hotkeys_register_and_trigger(qtbot, lyr):
    settings, make = lyr
    # 叫出選單的預設組合在測試裡明確關掉（不在這台電腦上真的註冊它）
    assert settings.save({"overlay.hotkeys.adjust_plus10": "Ctrl+Alt+Shift+F21", "overlay.hotkeys.adjust_reset": "Ctrl+Alt+Shift+F20",
                          "overlay.hotkeys.menu": ""}).ok
    x = make()
    assert x.hotkeys.status == {"visible": "none", "interactive": "none", "adjust_plus10": "ok", "adjust_minus10": "none", "adjust_reset": "ok", "align": "none",
                                "menu": "none"}
    press(qtbot, x, "adjust_plus10")
    press(qtbot, x, "adjust_plus10")
    qtbot.waitUntil(lambda: x.adjust_ms == 20, timeout=2000)
    press(qtbot, x, "adjust_reset")
    qtbot.waitUntil(lambda: x.adjust_ms == 0, timeout=2000)
    # 第二個執行個體拿同樣的組合：被佔用，提示一次
    y = make()
    assert y.hotkeys.status["adjust_plus10"] == "taken"
    assert "overlay.hotkey_failed" in y.notified


def test_bad_keys_and_the_settings_page(qtbot, lyr):
    settings, make = lyr
    assert settings.save({"overlay.hotkeys.visible": "L"}).ok
    x = make()
    # 沒有修飾鍵的字母不能當熱鍵
    assert x.hotkeys.status["visible"] == "invalid"
    dlg = x.open_settings()
    qtbot.addWidget(dlg)
    dlg.show_page("hotkeys")
    assert dlg.hotkey_state["visible"].text() == "此按鍵無法作為熱鍵"
    # 錄好就註冊、顯示結果
    dlg._hotkey_recorded("interactive", "Ctrl+Alt+Shift+F19")
    assert x.hotkeys.status["interactive"] == "ok"
    assert dlg.hotkey_state["interactive"].text() == "已註冊"
    dlg._hotkey_recorded("visible", "")
    assert x.hotkeys.status["visible"] == "none"
    # 取消：放掉新註冊的、還原成原本的
    dlg.reject()
    assert x.hotkeys.status["interactive"] == "none"
    assert x.hotkeys.status["visible"] == "invalid"
    assert settings.load().get("overlay.hotkeys.interactive") is None


def test_recorder_keeps_escape_and_enter():
    from karastella_lyrics.settings_dialog import KeyRecorder
    from PySide6.QtCore import QEvent, Qt
    from PySide6.QtGui import QKeyEvent, QKeySequence

    r = KeyRecorder()
    r.setKeySequence(QKeySequence("Ctrl+Alt+K"))
    r._before = r.keySequence()
    got = []
    r.recorded.connect(got.append)
    r.keyPressEvent(QKeyEvent(QEvent.Type.KeyPress, Qt.Key.Key_Escape, Qt.KeyboardModifier.NoModifier))
    assert r.keySequence().toString() == QKeySequence("Ctrl+Alt+K").toString()
    assert got == []


@pytest.mark.real_hotkey_defaults
def test_menu_hotkey_has_a_default_and_an_empty_string_turns_it_off():
    """叫出桌面歌詞選單（PV-173）：設定裡沒有時用預設；寫了空字串＝你明確不要。"""
    from karastella_lyrics.hotkeys import DEFAULTS, effective

    assert effective({})["menu"] == DEFAULTS["menu"] == "Ctrl+Alt+Shift+L"
    assert effective({"menu": ""})["menu"] is None
    assert effective({"menu": "Ctrl+Alt+F9"})["menu"] == "Ctrl+Alt+F9"
    assert effective(None)["visible"] is None


def test_menu_hotkey_opens_the_panel_without_a_tray(qtbot, lyr):
    settings, make = lyr
    assert settings.save({"overlay.hotkeys.menu": ""}).ok
    x = make()
    x.on_hotkey("menu")
    assert x.panel is not None and x.panel.isVisible()
    x.panel.hide()
