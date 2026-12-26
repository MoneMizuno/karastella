"""工具 ▸ 修復捷徑…：只動 Karastella 自己的捷徑；確認後才寫。用假的狀態，不碰真的開始功能表與桌面。"""

from karastella_studio import links
from karastella_studio.links import LinksDialog


class Fake:
    def __init__(self, rows):
        self.rows = {(p, a): (s, t) for p, a, s, t in rows}
        self.calls = []

    def state(self):
        return [(p, a, s, t) for (p, a), (s, t) in self.rows.items()]

    def apply(self, place, app, enable):
        self.calls.append((place, app, enable))
        s, t = self.rows[(place, app)]
        if s == "other":
            return s, t
        self.rows[(place, app)] = ("current" if enable else "missing", None)
        return self.rows[(place, app)]


ROWS = [
    ("menu", "studio", "current", None),
    ("menu", "lyrics", "stale", r"C:\Old\Kotonoha Lyrics.exe"),
    ("desktop", "studio", "missing", None),
    ("desktop", "lyrics", "other", r"C:\Elsewhere\other.exe"),
    ("startup", "lyrics", "missing", None),
]


def test_checkboxes_follow_the_state_and_other_peoples_links_are_locked(qtbot):
    f = Fake(ROWS)
    d = LinksDialog(None, f.state, f.apply)
    qtbot.addWidget(d)
    b = d.boxes
    assert b[("menu", "studio")].isChecked() and b[("menu", "lyrics")].isChecked()
    assert not b[("desktop", "studio")].isChecked()
    assert not b[("desktop", "lyrics")].isEnabled()
    # 沒動任何勾選：只有舊位置的那一個要修
    assert d.changes() == [("menu", "lyrics", True)]


def test_status_sits_on_its_own_line_without_brackets(qtbot):
    from PySide6.QtWidgets import QLabel

    f = Fake(ROWS)
    d = LinksDialog(None, f.state, f.apply)
    qtbot.addWidget(d)
    for key, b in d.boxes.items():
        s = d.statuses[key].text()
        assert s and s not in b.text()
        assert s[:1] not in "（(" and s[-1:] not in "）)"
    assert r"C:\Old\Kotonoha Lyrics.exe" in d.statuses[("menu", "lyrics")].text()
    # 只有同名但不是 Karastella 的那一列帶警示圖示
    icons = [w for w in d.findChildren(QLabel) if w.pixmap() is not None and not w.pixmap().isNull()]
    assert len(icons) == 1
    assert links.status_line("missing", None) == links.status_text("missing", None)[1:-1]


def test_changes_create_remove_and_never_touch_others(qtbot):
    f = Fake(ROWS)
    d = LinksDialog(None, f.state, f.apply)
    qtbot.addWidget(d)
    d.boxes[("desktop", "lyrics")].setChecked(True)  # 鎖住的：照樣不算
    d.boxes[("startup", "lyrics")].setChecked(True)
    d.boxes[("menu", "studio")].setChecked(False)
    ch = d.changes()
    assert ("startup", "lyrics", True) in ch and ("menu", "studio", False) in ch
    assert all(c[:2] != ("desktop", "lyrics") for c in ch)
    text = d.confirm_text(ch)
    assert text.count("・") == len(ch)
    assert d.run_changes(ch) == []
    assert f.rows[("startup", "lyrics")][0] == "current" and f.rows[("menu", "studio")][0] == "missing"
    assert f.rows[("desktop", "lyrics")][0] == "other"


def test_nothing_is_written_without_the_second_confirmation(qtbot, monkeypatch):
    from karastella_qt.commands import Command, Registry

    f = Fake(ROWS)
    reg = Registry({"tools.repairShortcuts": "修復捷徑…(&L)"})
    reg.register(Command("tools.repairShortcuts"))
    told = []
    monkeypatch.setattr(links.Links, "run", staticmethod(lambda d: d.Accepted if hasattr(d, "Accepted") else 1))
    monkeypatch.setattr(links.Links, "tell", staticmethod(lambda parent, title, text: told.append(text)))
    monkeypatch.setattr(links.Links, "ask", staticmethod(lambda parent, title, text: False))
    keep = links.Links(None, reg, "C:/Program", state=f.state, apply=f.apply)  # 正式程式存在 win.links；沒存的話連線會跟著被回收
    reg.action("tools.repairShortcuts").trigger()
    assert f.calls == [], "第二次確認按否：什麼都不寫"
    monkeypatch.setattr(links.Links, "ask", staticmethod(lambda parent, title, text: True))
    reg.action("tools.repairShortcuts").trigger()
    assert f.calls == [("menu", "lyrics", True)]
    assert told and told[-1]
    del keep


def test_development_build_has_no_repair_command(qtbot):
    from karastella_studio.app import build_main_window

    win = build_main_window()
    qtbot.addWidget(win)
    assert "tools.repairShortcuts" not in win.commands.ids()
    assert not links.available(None)
