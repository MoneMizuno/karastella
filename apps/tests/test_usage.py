"""開發用的使用計數器：只在 alpha 的發行物作用；只記 ID 的次數；beta 以後的發行物不放。"""

import sys
from pathlib import Path
from types import SimpleNamespace

import pytest
from karastella_qt import usage
from karastella_qt.commands import Command, Registry

ROOT = Path(__file__).resolve().parents[2]


class FakeSettings:
    def __init__(self):
        self.state = {"recent": ["keep-me"]}
        self.saves = 0

    def ui_state(self):
        return dict(self.state), None, []

    def save_ui_state(self, state):
        self.state = dict(state)
        self.saves += 1
        return SimpleNamespace(ok=True, code=None)


@pytest.fixture
def counted(qapp):
    reg = Registry({"file.open": "開啟", "edit.undo": "復原"})
    reg.register(Command("file.open"))
    reg.register(Command("edit.undo"))
    s = FakeSettings()
    c = usage.install("studio", qapp, s, reg, None, "0.1.0", force=True)
    yield c, reg, s
    c._timer.stop()
    qapp.removeEventFilter(c._filter)
    usage.uninstall()


def test_the_development_tree_has_no_channel_so_nothing_counts():
    assert usage.channel() == ""
    assert not usage.enabled()


def test_studio_shows_the_menu_item_only_when_counting(qtbot):
    from karastella_studio.app import build_main_window

    win = build_main_window()
    qtbot.addWidget(win)
    assert "help.devStats" not in win.commands.ids()


def test_commands_and_taps_are_counted_by_id_and_saved_without_touching_other_state(counted):
    c, reg, s = counted
    reg.action("file.open").trigger()
    reg.action("file.open").trigger()
    reg.action("edit.undo").trigger()
    usage.bump("tap.stamp")
    assert c.totals() == {"cmd:file.open": 2, "cmd:edit.undo": 1, "tap.stamp": 1}
    assert c.flush()
    saved = s.state["dev_usage_studio"]
    assert saved["format"] == 1 and saved["version"] == "0.1.0"
    assert list(saved["days"].values())[0]["cmd:file.open"] == 2
    assert s.state["recent"] == ["keep-me"]
    # 沒有變動就不再寫
    assert not c.flush()
    assert s.saves == 1


def test_warnings_and_errors_are_counted_by_code_only(qapp):
    reg = Registry({})
    s = FakeSettings()
    written = []
    logger = SimpleNamespace(write=written.append)
    c = usage.install("lyrics", qapp, s, reg, logger, "0.1.0", force=True)
    try:
        logger.write({"severity": "warning", "code": "audio.device_lost", "message": "某個檔名.lrc 很私人"})
        logger.write({"severity": "info", "code": "x.y", "message": ""})
        assert written and len(written) == 2
        assert c.totals() == {"log.warning:audio.device_lost": 1}
        assert "某個檔名" not in repr(c.data)
    finally:
        c._timer.stop()
        qapp.removeEventFilter(c._filter)
        usage.uninstall()


def test_reset_clears_and_old_days_are_dropped(counted):
    c, reg, s = counted
    days = c.data["days"]
    for i in range(130):
        days[f"2000-01-{i:03d}"] = {"cmd:file.open": 1}
    c.dirty = True
    c.flush()
    assert len(s.state["dev_usage_studio"]["days"]) == 120
    c.reset()
    assert s.state["dev_usage_studio"]["days"] == {}


def test_release_puts_the_counter_only_in_alpha(tmp_path):
    sys.path.insert(0, str(ROOT / "tools"))
    try:
        import release
    finally:
        sys.path.pop(0)
    alpha, beta = tmp_path / "a", tmp_path / "b"
    made_a, made_b = set(), set()
    release.place_apps(alpha, made_a, "alpha")
    release.place_apps(beta, made_b, "beta")
    assert (alpha / "app" / "karastella_qt" / "usage_dev.py").is_file()
    assert (alpha / "app" / "karastella_qt" / "channel.txt").read_text(encoding="utf-8").strip() == "alpha"
    assert not (beta / "app" / "karastella_qt" / "usage_dev.py").exists()
    assert not (beta / "app" / "karastella_qt" / "channel.txt").exists()
    # 入口還在（import 不會壞），但沒有實作與 channel.txt＝不作用
    assert (beta / "app" / "karastella_qt" / "usage.py").is_file()
    # 閘門：alpha 以外看到實作就不產出
    (beta / "app" / "karastella_qt" / "usage_dev.py").write_text("", encoding="utf-8")
    with pytest.raises(release.Fail):
        release.gate(beta, made_b | {beta / "app" / "karastella_qt" / "usage_dev.py"}, "beta")


def test_the_dialog_shows_both_programs_copies_and_resets(qtbot, qapp, monkeypatch):
    from karastella_studio import helpmenu
    from karastella_studio.app import build_main_window

    monkeypatch.setattr(usage, "enabled", lambda: True)
    s = FakeSettings()
    s.state["dev_usage_lyrics"] = {"format": 1, "app": "lyrics", "days": {"2000-01-01": {"cmd:lyrics.hide": 3}}}
    win = build_main_window()
    qtbot.addWidget(win)
    win.settings_store = s
    assert "help.devStats" in win.commands.ids()
    win.usage = usage.install("studio", qapp, s, win.commands, None, "0.1.0", force=True)
    shown = []
    monkeypatch.setattr(helpmenu.Help, "run", staticmethod(lambda d: shown.append(d)))
    try:
        win.commands.action("file.new").trigger()
        win.commands.action("help.devStats").trigger()
        dlg = shown[-1]
        text = dlg.text()
        assert '"cmd:file.new": 1' in text and '"cmd:lyrics.hide": 3' in text
        from PySide6.QtWidgets import QPushButton

        dlg.findChild(QPushButton, "dialog.devStats.reset").click()
        assert '"cmd:file.new"' not in dlg.text()
        assert s.state["dev_usage_studio"]["days"] == {}
    finally:
        win.usage._timer.stop()
        qapp.removeEventFilter(win.usage._filter)
        usage.uninstall()
