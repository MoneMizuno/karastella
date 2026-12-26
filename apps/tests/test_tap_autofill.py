"""打點時自動補停留字元（space-pullback §7.1 P-2；PV-106）：預設關；第一次進打點模式時的說明（開啟／確認／不再提醒）；
「每蓋一下就補」與「離開打點模式時列出來」。歌詞是合成的假名與英文字母；用靜音的合成 WAV、音量 0。"""

import pytest
from karastella_studio import autofill_intro
from karastella_studio.app import build_main_window
from PySide6.QtWidgets import QDialog, QLabel
from test_transport import make_wav, needs_output

# 「あ 」的空白沒有時間（併在「あ」的尾巴）
LYRICS = "[00:01.00]<00:01.00>あ <00:02.00>い<00:03.00>\n"


def open_window(qtbot, language, tmp_path):
    from karastella_qt.settings import Settings

    language("zh-Hant-TW")
    win = build_main_window(settings=Settings(tmp_path / "config"))
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    win.transport.set_volume(0)
    lrc = tmp_path / "song.lrc"
    lrc.write_text(LYRICS, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    win.transport.load_path(make_wav(tmp_path / "s.wav", 6.0))
    qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    win.document.table.setFocus()
    return win


def unit_texts(win):
    import json

    d = json.loads(win.document.session._ir_json())
    return [w["text"] for w in d["tracks"][0]["lines"][0]["words"]]


@needs_output
def test_default_is_off_and_the_intro_shows_until_never(qtbot, language, tmp_path, monkeypatch):
    win = open_window(qtbot, language, tmp_path)
    settings = win.tapping.settings
    assert autofill_intro.should_show(settings)
    shown = []

    def answer(dlg):
        shown.append(dlg)
        assert dlg.findChild(QLabel, "autofillIntro.before") is not None
        # 標點會切成自己的一格：第一次就說
        assert "獨立的一格" in dlg.findChild(QLabel, "autofillIntro.cell").text()
        return QDialog.DialogCode.Rejected

    monkeypatch.setattr(autofill_intro.AutofillIntro, "run", staticmethod(answer))
    # 「確認」：不開、下次還會跳
    win.tapping.enter_mode()
    assert len(shown) == 1 and win.tapping.autofill == "off"
    win.tapping.exit_mode()
    win.tapping.enter_mode()
    assert len(shown) == 2
    win.tapping.exit_mode()

    # 勾「不再提醒」後按「確認」：不再跳、照樣是關的
    def never(dlg):
        shown.append(dlg)
        dlg.never.setChecked(True)
        return QDialog.DialogCode.Rejected

    monkeypatch.setattr(autofill_intro.AutofillIntro, "run", staticmethod(never))
    win.tapping.enter_mode()
    win.tapping.exit_mode()
    assert len(shown) == 3 and not autofill_intro.should_show(settings)
    win.tapping.enter_mode()
    assert len(shown) == 3 and win.tapping.autofill == "off"
    win.tapping.exit_mode()


@needs_output
def test_turning_it_on_fills_on_each_stamp(qtbot, language, tmp_path, monkeypatch):
    win = open_window(qtbot, language, tmp_path)

    def enable(dlg):
        dlg.mode_tap.setChecked(True)
        return QDialog.DialogCode.Accepted

    monkeypatch.setattr(autofill_intro.AutofillIntro, "run", staticmethod(enable))
    win.tapping.enter_mode()
    assert win.tapping.autofill == "tap"
    win.tapping.set_target("word")
    assert win.tapping.settings.load().get("timing.stall_autofill_write") == "tap"
    s = win.document.session
    s.tap_stamp_at(1000, True)
    s.tap_stamp_at(2100, True)
    assert unit_texts(win) == ["あ", " ", "い"]
    win.tapping.exit_mode()
    # 開了之後不再跳說明
    assert not autofill_intro.should_show(win.tapping.settings)


@needs_output
def test_exit_mode_lists_the_tapped_lines(qtbot, language, tmp_path, monkeypatch):
    win = open_window(qtbot, language, tmp_path)
    assert win.tapping.settings.save({"timing.stall_autofill_write": "exit"}).ok
    opened = []
    monkeypatch.setattr(win.tidying, "open", lambda kind, scope="all", quiet=False: opened.append((kind, scope, quiet)))
    win.tapping.enter_mode()
    assert win.tapping.autofill == "exit"
    # 沒蓋過：離開時不跳
    win.tapping.exit_mode()
    qtbot.wait(50)
    assert opened == []
    win.tapping.enter_mode()
    win.tapping.set_target("word")
    win.document.session.tap_stamp_at(1000, True)
    win.document.session.tap_stamp_at(2100, True)
    assert unit_texts(win) == ["あ ", "い"]
    win.tapping.exit_mode()
    qtbot.waitUntil(lambda: opened == [("stall_fill", "tapped", True)], timeout=2000)
    # 真的影響預覽：這次蓋過的那一段
    plan = win.document.session.tidy_plan("stall_fill", scope="tapped", stall=win.tidying.options())
    assert [it["text"] for it in plan["items"]] == [" "]


@needs_output
def test_switching_documents_lists_on_the_old_one_first(qtbot, language, tmp_path, monkeypatch):
    """打點中直接開別的檔：在換之前、舊文件上列出來，問未存變更在它之後。"""
    win = open_window(qtbot, language, tmp_path)
    assert win.tapping.settings.save({"timing.stall_autofill_write": "exit"}).ok
    order = []
    old = win.document.session
    monkeypatch.setattr(
        win.tidying, "open", lambda kind, scope="all", quiet=False: order.append(("tidy", kind, scope, win.document.session is old))
    )
    from karastella_studio import document

    monkeypatch.setattr(document, "ask_unsaved", lambda w, name: order.append(("ask", name)) or "discard")
    win.tapping.enter_mode()
    win.tapping.set_target("word")
    old.tap_stamp_at(1000, True)
    old.tap_stamp_at(2100, True)
    other = tmp_path / "other.lrc"
    other.write_text(LYRICS, encoding="utf-8")
    win.document.open_path(other)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    assert order == [("tidy", "stall_fill", "tapped", True), ("ask", "song.lrc")]
    assert win.tapping.state == "off" and win.document.session is not old
