"""指定每組的角色：提示列的「角色不對？」、工具 ▸ 慣例 Profile ▸ 指定每組的角色…。
文件是合成的句子（不是歌詞）；對話框不真的叫出來（換掉 run）。"""

from karastella_studio import recognition
from karastella_studio.app import build_main_window
from PySide6.QtWidgets import QDialog, QLabel

# 五組：原文、假名、英文
GROUPS = [
    ("雪の降る街", "ゆきのふるまち", "snowy town"),
    ("君の名前", "きみのなまえ", "your name"),
    ("青い海", "あおいうみ", "blue sea"),
    ("東京の空", "とうきょうのそら", "tokyo sky"),
    ("明日の朝", "あしたのあさ", "tomorrow morning"),
]
TEXT = "".join(f"[00:{2 * i + 1:02d}.00]{a}\n[00:{2 * i + 1:02d}.00]{b}\n[00:{2 * i + 1:02d}.00]{c}\n" for i, (a, b, c) in enumerate(GROUPS))


def open_window(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    p = tmp_path / "three.lrc"
    p.write_text(TEXT, encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    return win


def texts(win, kind):
    s = win.document.session
    return ["".join(u[1] for u in r[7]) for r in s.rows(0, s.row_count()) if r[0] == kind]


def snapshot(win):
    s = win.document.session
    return [(r[0], "".join(u[1] for u in r[7])) for r in s.rows(0, s.row_count())]


def test_roles_reassign_the_whole_song(qtbot, language, tmp_path, monkeypatch):
    win = open_window(qtbot, language, tmp_path)
    s = win.document.session
    before = snapshot(win)
    seen = {}

    def answer(d):
        seen["title"] = d.windowTitle()
        seen["cell"] = d.findChild(QLabel, "roles.cell.1.0").text()
        seen["defaults"] = d.roles()
        seen["first"] = d.boxes[0].isEnabled()
        # 故意說第 2 行是翻譯、第 3 行是羅馬字
        d.set_role(1, "translation")
        d.set_role(2, "romanization")
        return QDialog.DialogCode.Accepted

    monkeypatch.setattr(recognition.Recognition, "run", staticmethod(answer))
    win.commands.action("tools.conventions.roles").trigger()
    # 對話框：先還原了開檔時的辨識，所以第 1 組的第 2 行是假名行原本的文字
    assert seen["title"] == "指定每組的角色" and seen["cell"] == "ゆきのふるまち"
    assert seen["defaults"] == ["main", "kana", "translation"] and seen["first"] is False
    assert texts(win, "main") == [g[0] for g in GROUPS]
    assert texts(win, "translation") == [g[1] for g in GROUPS]
    assert texts(win, "romanization") == [g[2] for g in GROUPS]
    # 同一種只建一條軌
    roles = [r for _t, r, _l in s.track_list()]
    assert roles.count("translation") == 1 and roles.count("romanization") == 1
    assert "已依指定的角色重新分軌：5 組、10 行" in win.statusBar().currentMessage()
    # 兩個復原步驟：指定角色、還原開檔時的辨識
    undo = win.commands.action("edit.undo")
    undo.trigger()
    undo.trigger()
    assert snapshot(win) == before


def test_cancel_puts_the_recognition_back(qtbot, language, tmp_path, monkeypatch):
    win = open_window(qtbot, language, tmp_path)
    before = snapshot(win)
    monkeypatch.setattr(recognition.Recognition, "run", staticmethod(lambda d: QDialog.DialogCode.Rejected))
    win.commands.action("tools.conventions.roles").trigger()
    assert snapshot(win) == before


def test_prompt_bar_offers_it_after_open(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    doc = win.document
    assert doc.prompt.isVisible() and doc.prompt_roles.isVisible() and doc.prompt_roles.text() == "角色不對？"


def open_with_settings(qtbot, language, tmp_path):
    from karastella_qt.settings import Settings

    language("zh-Hant-TW")
    config = tmp_path / "config"
    settings = Settings(config)
    win = build_main_window(config_dir=config, settings=settings)
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    p = tmp_path / "three.lrc"
    if not p.exists():
        p.write_text(TEXT, encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    return win, settings


def record_of(win, settings):
    import json

    return settings.record("lyrics", json.loads(win.document.session.song_record_key()))


def test_assigned_roles_are_remembered_for_the_song(qtbot, language, tmp_path, monkeypatch):
    """指定 → 關 → 重開同一首：角色照指定的（這首記住的設定；交接 1-6）。復原那一步時紀錄跟著拿掉。"""
    win, settings = open_with_settings(qtbot, language, tmp_path)

    def answer(d):
        d.set_role(1, "translation")
        d.set_role(2, "romanization")
        return QDialog.DialogCode.Accepted

    monkeypatch.setattr(recognition.Recognition, "run", staticmethod(answer))
    win.commands.action("tools.conventions.roles").trigger()
    assert win.document.session.assigned_roles() == ["main", "translation", "romanization"]
    assert record_of(win, settings)["roles"] == ["main", "translation", "romanization"]
    assert "指定每組的角色" in win.commands.action("edit.undo").text()
    after = snapshot(win)
    # 復原：紀錄裡的角色拿掉；重做：回來
    win.commands.action("edit.undo").trigger()
    assert "roles" not in (record_of(win, settings) or {})
    win.commands.action("edit.redo").trigger()
    assert record_of(win, settings)["roles"] == ["main", "translation", "romanization"]
    # 關掉、另開一個視窗重開同一首：照指定的角色分好、不算未存變更、提示列說明
    win.close()
    win2, _ = open_with_settings(qtbot, language, tmp_path)
    s2 = win2.document.session
    assert snapshot(win2) == after
    assert texts(win2, "translation") == [g[1] for g in GROUPS]
    assert texts(win2, "romanization") == [g[2] for g in GROUPS]
    assert s2.record_roles() is True and s2.assigned_roles() == ["main", "translation", "romanization"]
    assert not s2.dirty
    assert "依這首記住的設定：依指定的角色分軌。" in win2.document.prompt_text.text()
