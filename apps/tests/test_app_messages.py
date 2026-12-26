"""Studio 與桌面歌詞之間的訊息（design/lyrics-ui §4、§8）與控制面板。

訊息一律不真的送出、不啟動對方（conftest 的 `cross_app_messages` 換成記錄）；收的一方直接呼叫處理函式。
"""

import sys

import pytest


@pytest.fixture
def lyr(qapp, tmp_path):
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings

    settings = Settings(tmp_path / "config")
    lyr = Lyrics(settings, None, None, tmp_path / "config", workdir=None, tray=False)
    lyr.explain_panel_close = False
    yield lyr
    dlg = getattr(lyr, "settings_dialog", None)
    if dlg is not None and dlg.isVisible():
        dlg.reject()
    lyr.close()


def test_launch_command_reuses_the_interpreter_and_entry(monkeypatch):
    from karastella_qt import instance

    monkeypatch.setattr(sys, "orig_argv", [r"C:\py\python.exe", "-I", "-B", "-X", "utf8", r"apps\run_studio.py", "x.lrc"])
    cmd = instance.launch_command("lyrics", ["--open-settings=fonts"])
    assert cmd[:5] == [r"C:\py\python.exe", "-I", "-B", "-X", "utf8"]
    assert cmd[5].endswith("run_lyrics.py") and cmd[6:] == ["--open-settings=fonts"]


def test_deliver_launches_only_for_user_actions(cross_app_messages):
    from karastella_qt import instance

    # 設定改了：對方沒在執行就略過
    assert instance.deliver("lyrics", "settings_changed", None, what="config") == "skipped"
    # 你按的：啟動對方，要求放在命令列
    assert instance.deliver("lyrics", "open_settings", ["--open-settings=players"], page="players") == "launched"
    assert cross_app_messages["launched"] == [("lyrics", ["--open-settings=players"])]


def test_studio_args_and_handoff(tmp_path):
    from karastella_studio import messages

    a = messages.parse_args([str(tmp_path / "a.lrc"), f"--audio={tmp_path / 'a.flac'}", "--open-options=general"])
    assert a["files"] == [str(tmp_path / "a.lrc")] and a["audio"] == str(tmp_path / "a.flac") and a["open_options"] == "general"
    h = messages.handoff(a)
    assert h[0] == ("open", {"path": str(tmp_path / "a.lrc"), "audio": str(tmp_path / "a.flac")})
    assert h[1] == ("open_options", {"page": "general"})
    assert messages.handoff(messages.parse_args([])) == [("activate", {})]
    assert messages.handoff(messages.parse_args([f"--import-embedded={tmp_path / 'm.mp3'}"])) == [("import_embedded", {"audio": str(tmp_path / "m.mp3")})]


def test_unused_name(tmp_path):
    from karastella_studio.messages import unused_name

    assert unused_name(tmp_path, "Song").name == "Song.lrc"
    (tmp_path / "Song.lrc").write_text("x", encoding="utf-8")
    assert unused_name(tmp_path, "Song").name == "Song (2).lrc"
    assert unused_name(tmp_path, 'a:b/c?').name == "a_b_c_.lrc"


def test_lyrics_handles_open_settings_and_settings_changed(qtbot, lyr):
    dlg = lyr.open_settings("players")
    qtbot.addWidget(dlg)
    assert dlg.stack.currentWidget().objectName() == "lyricsSettings.page.players"
    # 不在允許清單的頁：照樣打開，停在原本那一頁
    lyr.open_settings("../etc")
    assert dlg.stack.currentWidget().objectName() == "lyricsSettings.page.players"
    dlg.reject()
    # 另一個程式改了設定：照設定模組重讀
    assert lyr.settings.save({"overlay.font_scale": 130}).ok
    lyr.reload_settings("config")
    assert lyr.overlay.host.main_px() == pytest.approx(48 * 1.3)


def test_lyrics_language_change_prompts_to_restart(qtbot, lyr, monkeypatch):
    from PySide6.QtWidgets import QMessageBox

    lyr.language = "zh-Hant-TW"
    asked = []
    monkeypatch.setattr(QMessageBox, "exec", lambda self: asked.append(self.text()) or 0)
    monkeypatch.setattr(QMessageBox, "clickedButton", lambda self: None)
    assert lyr.settings.save({"general.ui_language": "en"}).ok
    lyr.reload_settings("config")
    assert len(asked) == 1 and not lyr.restart_requested
    # 同一個語言再通知一次：不再問
    lyr.reload_settings("config")
    assert len(asked) == 1


def test_open_in_editor_sends_paths_or_import(lyr, cross_app_messages, tmp_path):
    from karastella_lyrics.finder import Result

    audio = tmp_path / "song.flac"
    lrc = tmp_path / "song.lrc"
    lyr.song = {"path": str(audio), "title": "Song"}
    lyr.result = Result("ok", lyr.song, candidate={"layer": "workdir", "path": str(lrc)})
    assert lyr.open_in_editor() == "launched"
    assert cross_app_messages["sent"][-1] == ("studio", "open", {"path": str(lrc), "audio": str(audio)})
    assert cross_app_messages["launched"][-1] == ("studio", [str(lrc), f"--audio={audio}"])
    lyr.result = Result("ok", lyr.song, candidate={"layer": "embedded", "path": None})
    lyr.open_in_editor()
    assert cross_app_messages["sent"][-1] == ("studio", "import_embedded", {"audio": str(audio)})


def test_settings_ok_tells_studio(qtbot, lyr, cross_app_messages):
    dlg = lyr.open_settings()
    qtbot.addWidget(dlg)
    dlg.widgets["overlay.offset_ms"].setValue(30)
    dlg.accept()
    assert ("studio", "settings_changed", {"what": "config"}) in cross_app_messages["sent"]


def test_control_panel_shares_the_l1_actions(qtbot, lyr):
    p = lyr.show_panel()
    qtbot.addWidget(p)
    assert p.isVisible()
    assert not lyr.reg.action("lyrics.panel").isEnabled()
    b = p.buttons["lyrics.adjust.plus10"]
    b.click()
    b.click()
    assert lyr.adjust_ms == 20
    assert "+20" in p.adjust.text()
    # 勾選跟著動作
    lyr.reg.action("lyrics.visible").setChecked(False)
    assert not p.buttons["lyrics.visible"].isChecked()
    # 更多＝整份 L1（同一組動作）
    m = p.l1_menu()
    ids = [a.objectName() for a in m.actions() if a.objectName()]
    assert "lyrics.settings" in ids and "lyrics.quit" in ids
    m.close()
    # 關閉＝收起來
    p.close()
    assert not p.isVisible() and lyr.panel is p
    assert lyr.reg.action("lyrics.panel").isEnabled()


def test_tray_disappearing_and_coming_back(qtbot, lyr, monkeypatch):
    from PySide6.QtWidgets import QSystemTrayIcon

    lyr._want_tray = True
    avail = {"v": False}
    monkeypatch.setattr(QSystemTrayIcon, "isSystemTrayAvailable", staticmethod(lambda: avail["v"]))
    built = []
    monkeypatch.setattr(lyr, "_build_tray", lambda: (built.append(1), setattr(lyr, "tray", QSystemTrayIcon())))
    # 沒有系統匣：自動打開控制面板
    lyr.check_tray()
    assert lyr.panel is not None and lyr.panel.isVisible() and lyr.panel.auto_opened
    # 系統匣出現：建系統匣、收起自動打開的控制面板
    avail["v"] = True
    lyr.check_tray()
    assert built and not lyr.panel.isVisible()
    # 你自己打開的不收
    lyr.show_panel()
    lyr.check_tray()
    assert lyr.panel.isVisible() and not lyr.panel.auto_opened
    # 系統匣消失：開控制面板
    avail["v"] = False
    lyr.check_tray()
    assert lyr.tray is None and lyr.panel.isVisible()
