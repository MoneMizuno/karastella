"""開檔時的辨識結果（design/dialogs §9.3；studio-ui §1.7）：逐項還原、重新套用、連帶還原、一鍵還原、之後被改過的停用、
沒有辨識結果時的原因。對話框不真的叫出來（換掉 Recognition.run、Segmenting.run）。文件是合成的（不是歌詞）。"""

import pytest
from karastella_studio import recognition, segmenting
from karastella_studio.app import build_main_window
from PySide6.QtCore import Qt
from PySide6.QtWidgets import QDialog

# 主行＋翻譯行三組，最後一行沒有翻譯
TEXT = (
    "[ti:sample]\n[00:01.00]海を見る\n[00:01.00]看見大海\n[00:04.00]山に登る\n[00:04.00]攀登高山\n"
    "[00:07.00]空が青い\n[00:07.00]天空很藍\n[00:10.00]風が吹く\n"
)


def open_window(qtbot, language, tmp_path, text=TEXT, lang="zh-Hant-TW"):
    language(lang)
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    p = tmp_path / "song.lrc"
    p.write_text(text, encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    return win


@pytest.fixture
def run(monkeypatch):
    state = {"answer": lambda d: QDialog.DialogCode.Rejected, "seen": []}

    def fake(d):
        state["seen"].append(d)
        return state["answer"](d)

    monkeypatch.setattr(recognition.Recognition, "run", staticmethod(fake))
    monkeypatch.setattr(segmenting.Segmenting, "run", staticmethod(fake))
    return state


def roles(win):
    return [role for _t, role, _l in win.document.session.track_list()]


def rows_of(dlg):
    return list(dlg._rows())


def test_prompt_bar_offers_view_and_revert(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    doc = win.document
    assert not doc.prompt.isHidden()
    assert "3 行分到翻譯軌" in doc.prompt_text.text()
    assert not doc.prompt_view.isHidden() and not doc.prompt_revert.isHidden()
    # 一鍵還原：翻譯軌不見了，提示列寫結果並只留「檢視…」
    doc.prompt_revert.click()
    assert roles(win) == ["main"]
    assert "還原 3 項、略過 0 項" in doc.prompt_text.text()
    assert not doc.prompt_view.isHidden() and doc.prompt_revert.isHidden()
    undo = win.commands.action("edit.undo")
    assert "還原開檔時的辨識（3 項）" in undo.text()
    undo.trigger()
    assert roles(win) == ["main", "translation"]
    # 再一鍵還原一次、再一次：沒有可以還原的，狀態列寫原因
    win.commands.action("tools.conventions.revert").trigger()
    win.commands.action("tools.conventions.revert").trigger()
    assert "沒有可還原的辨識" in win.statusBar().currentMessage()


def test_results_dialog_reverts_and_reapplies_item_by_item(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    s = win.document.session
    reg = win.commands

    def pick_first(d):
        assert d.objectName() == "dialog.recognition"
        # 分到哪條軌的行：一區，依目標軌分一個小區，三列
        assert list(d.sections) == ["moved"]
        top = d.sections["moved"]
        assert top.childCount() == 1 and "翻譯 1" in top.child(0).text(0)
        rows = rows_of(d)
        assert len(rows) == 3 and all(it.flags() & Qt.ItemFlag.ItemIsUserCheckable for it, _e in rows)
        assert top.checkState(0) == Qt.CheckState.Unchecked
        assert not d.apply_button.isEnabled()
        # 勾第一列：分區變成部分勾選、套用按鈕寫一項
        first = min(rows, key=lambda r: r[1]["index"])
        first[0].setCheckState(0, Qt.CheckState.Checked)
        assert top.checkState(0) == Qt.CheckState.PartiallyChecked
        assert d.apply_button.text().startswith("套用（還原 1 項、重新套用 0 項）")
        return QDialog.DialogCode.Accepted

    run["answer"] = pick_first
    reg.action("tools.conventions.openResults").trigger()
    main = [r for r in s.rows(0, s.row_count()) if r[0] != "pair"]
    assert "還原 1 項、重新套用 0 項" in win.statusBar().currentMessage()
    # 第一行翻譯回到主軌
    texts = ["".join(u[1] for u in r[7]) for r in s.rows(0, s.row_count())]
    assert texts[:2] == ["海を見る", "看見大海"] and main

    def reapply_and_revert_rest(d):
        rows = sorted(rows_of(d), key=lambda r: r[1]["index"])
        # 已還原的那一項勾著；整區勾選 → 其他兩項也還原；再取消第一項 → 重新套用
        assert rows[0][0].checkState(0) == Qt.CheckState.Checked
        d.set_section(d.sections["moved"], True)
        assert d.sections["moved"].checkState(0) == Qt.CheckState.Checked
        d.set_unit(rows[0][1]["unit"], False)
        assert d.counts() == (2, 1)
        return QDialog.DialogCode.Accepted

    run["answer"] = reapply_and_revert_rest
    reg.action("tools.conventions.openResults").trigger()
    assert "還原 2 項、重新套用 1 項" in win.statusBar().currentMessage()
    units = s.recognition_units()
    assert [state for _i, state in units] == ["recognized", "reverted", "reverted"]
    # 一步復原
    reg.action("edit.undo").trigger()
    assert [state for _i, state in s.recognition_units()] == ["reverted", "recognized", "recognized"]


def test_edited_items_are_disabled(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    s = win.document.session
    # 刪掉一行翻譯（第一行的翻譯）：那一項變成「之後被改過」
    tr = next(t for t, role, _l in s.track_list() if role == "translation")
    rows = s.rows(0, s.row_count())
    first_tr = next(r for r in rows if r[1] == tr)
    win.editing.on_click(first_tr[1], first_tr[2], "head")
    run["answer"] = lambda d: QDialog.DialogCode.Accepted
    win.commands.action("lyric.deleteLine").trigger()
    assert sum(1 for r in s.rows(0, s.row_count()) if r[1] == tr) == 2
    seen = {}

    def look(d):
        if d.objectName() != "dialog.recognition":
            return QDialog.DialogCode.Accepted
        rows = rows_of(d)
        off = [e for it, e in rows if it.isDisabled()]
        seen["off"] = len(off)
        seen["status"] = [it.text(3) for it, _e in rows if it.isDisabled()]
        d.set_section(d.sections["moved"], True)
        return QDialog.DialogCode.Accepted

    run["answer"] = look
    win.commands.action("tools.conventions.openResults").trigger()
    assert seen["off"] == 1 and "之後已被修改" in seen["status"][0]
    # 其他兩項照還原；被改過的那一項沒動
    assert [state for _i, state in s.recognition_units()].count("reverted") == 2
    # 復原刪除之後，那一項恢復可用
    win.commands.action("edit.undo").trigger()
    win.commands.action("edit.undo").trigger()
    assert [state for _i, state in s.recognition_units()] == ["recognized"] * 3


def test_linked_items_revert_together(qtbot, language, tmp_path, run):
    # 資訊區塊：製作資訊的行（資訊行＋補進 credits）碰到同一欄（credits），一起還原
    text = (
        "[ti:Sample Song]\n[00:00.50]「Sample Song」\n[00:01.00]作詞：A\n[00:01.50]作曲：B\n"
        "[00:05.00]春の風が吹く\n[00:08.00]夏の空は青い\n"
    )
    win = open_window(qtbot, language, tmp_path, text=text)
    s = win.document.session
    assert len(s.meta_spec()["credits"]) == 2
    seen = {}

    def look(d):
        rows = rows_of(d)
        credit = [(it, e) for it, e in rows if e["item"] == "credit_added"]
        seen["sections"] = list(d.sections)
        seen["status"] = credit[0][0].text(3)
        credit[0][0].setCheckState(0, Qt.CheckState.Checked)
        change = [(it, e) for it, e in rows if e["role"] == "change" and e["unit"] == credit[0][1]["unit"]]
        seen["checked"] = sum(1 for it, _e in change if it.checkState(0) == Qt.CheckState.Checked)
        seen["total"] = len(change)
        return QDialog.DialogCode.Accepted

    run["answer"] = look
    win.commands.action("tools.conventions.openResults").trigger()
    assert "credits" in seen["sections"] and "info" in seen["sections"]
    assert "連帶還原" in seen["status"]
    assert seen["total"] >= 4 and seen["checked"] == seen["total"]
    assert s.meta_spec()["credits"] == []


def test_no_result_says_why(qtbot, language, tmp_path, run):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.show()
    win.commands.action("tools.conventions.openResults").trigger()
    assert "沒有開檔時的辨識結果" in win.statusBar().currentMessage()
    assert not run["seen"]
    win.commands.action("tools.conventions.revert").trigger()
    assert "沒有開檔時的辨識結果" in win.statusBar().currentMessage()


def test_dialog_keyboard_and_menu(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    seen = {}

    def look(d):
        rows = sorted(rows_of(d), key=lambda r: r[1]["index"])
        d.tree.setCurrentItem(rows[1][0])
        d.toggle_current()
        seen["after_space"] = d.counts()
        menu = d.build_context_menu()
        names = [a.objectName() for a in menu.actions() if a.objectName()]
        seen["names"] = names
        # 收合這一區
        d.tree.setCurrentItem(rows[1][0])
        next(a for a in menu.actions() if a.objectName() == "recognition.collapse").trigger()
        seen["collapsed"] = not d.sections["moved"].isExpanded()
        d.jump_current()
        return QDialog.DialogCode.Rejected

    run["answer"] = look
    win.commands.action("tools.conventions.openResults").trigger()
    assert seen["after_space"] == (1, 0)
    assert seen["names"] == [
        "recognition.jump",
        "recognition.toggle",
        "recognition.checkSection",
        "recognition.uncheckSection",
        "recognition.collapse",
        "recognition.copy",
    ]
    assert seen["collapsed"]
    # 取消：沒有改動
    assert [state for _i, state in win.document.session.recognition_units()] == ["recognized"] * 3


def open_with_settings(qtbot, language, tmp_path, text=TEXT):
    from karastella_qt.settings import Settings

    language("zh-Hant-TW")
    config = tmp_path / "config"
    settings = Settings(config)
    win = build_main_window(config_dir=config, settings=settings)
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    p = tmp_path / "song.lrc"
    if not p.exists():
        p.write_text(text, encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    return win, settings


def record_of(win, settings):
    import json

    key = win.document.session.song_record_key()
    return settings.record("lyrics", json.loads(key))


def test_song_record_is_written_and_replayed(qtbot, language, tmp_path, run):
    win, settings = open_with_settings(qtbot, language, tmp_path)
    s = win.document.session
    assert record_of(win, settings) is None

    def pick_first(d):
        assert not d.no_split.isHidden()
        rows = sorted(rows_of(d), key=lambda r: r[1]["index"])
        d.set_unit(rows[0][1]["unit"], True)
        return QDialog.DialogCode.Accepted

    run["answer"] = pick_first
    win.commands.action("tools.conventions.openResults").trigger()
    rec = record_of(win, settings)
    assert rec is not None and not rec["no_split"] and len(rec["reverted"]) == 1
    assert rec["reverted"][0]["dest"] == "split.track:translation:1"
    # 移動選取不重寫紀錄；復原那一步：紀錄跟著改（沒有要記的就拿掉）
    win.commands.action("edit.undo").trigger()
    assert record_of(win, settings) is None
    win.commands.action("edit.redo").trigger()
    assert len(record_of(win, settings)["reverted"]) == 1
    # 一鍵還原不寫紀錄
    win.commands.action("tools.conventions.revert").trigger()
    assert len(record_of(win, settings)["reverted"]) == 1
    # 另開一個視窗重開同一個檔：照紀錄還原了 1 項，不算未存變更
    win2, _ = open_with_settings(qtbot, language, tmp_path)
    s2 = win2.document.session
    assert "已依這首記住的設定還原 1 項。" in win2.document.prompt_text.text()
    assert win2.document.prompt_forget.isHidden()
    assert [state for _i, state in s2.recognition_units()] == ["reverted", "recognized", "recognized"]
    assert not s2.dirty
    assert s is not s2


def test_no_split_is_remembered(qtbot, language, tmp_path, run):
    win, settings = open_with_settings(qtbot, language, tmp_path)
    seen = {}

    def tick(d):
        d.no_split.setChecked(True)
        rows = rows_of(d)
        seen["disabled"] = all(it.isDisabled() for it, e in rows if e["role"] == "change")
        seen["counts"] = d.counts()
        return QDialog.DialogCode.Accepted

    run["answer"] = tick
    win.commands.action("tools.conventions.openResults").trigger()
    assert seen["disabled"] and seen["counts"] == (3, 0)
    assert roles(win) == ["main"]
    assert record_of(win, settings)["no_split"] is True
    # 重開：不跑自動分軌，提示列寫明
    win2, _ = open_with_settings(qtbot, language, tmp_path)
    assert roles(win2) == ["main"]
    assert "依這首記住的設定：不自動分軌。" in win2.document.prompt_text.text()

    # 取消勾選只是不再記住：這次的狀態不變
    def untick(d):
        assert d.no_split.isChecked()
        d.no_split.setChecked(False)
        assert d.apply_button.isEnabled()
        return QDialog.DialogCode.Accepted

    run["answer"] = untick
    run["seen"].clear()
    win2.commands.action("tools.conventions.openResults").trigger()
    # 這首只有分軌：沒有可列的項目，對話框照樣開（「這首不自動分軌」要能取消）
    assert len(run["seen"]) == 1
    assert record_of(win2, settings) is None
    assert roles(win2) == ["main"]


def test_unmatched_entries_can_be_dropped_from_the_record(qtbot, language, tmp_path, run):
    import json

    win, settings = open_with_settings(qtbot, language, tmp_path)
    key = json.loads(win.document.session.song_record_key())
    bogus = {"no_split": False, "reverted": [{"text": "not in this song", "dest": "split.reading", "ordinal": 0}]}
    assert settings.remember("lyrics", key, bogus).ok
    win2, _ = open_with_settings(qtbot, language, tmp_path)
    doc = win2.document
    assert "已依這首記住的設定還原 0 項；1 項無法對應，已略過。" in doc.prompt_text.text()
    assert not doc.prompt_forget.isHidden()
    doc.prompt_forget.click()
    assert settings.record("lyrics", key) is None
    assert doc.prompt_forget.isHidden()


def test_recognize_by_convention(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    s = win.document.session
    reg = win.commands
    # 開檔時已經分好了：再依慣例辨識沒有要改的
    reg.action("tools.conventions.recognize").trigger()
    assert "依慣例辨識未找到需要變更之處" in win.statusBar().currentMessage()
    assert not run["seen"]
    # 全部還原回主軌，再依慣例辨識：預覽預設全部套用；取消第二組
    reg.action("tools.conventions.revert").trigger()
    assert roles(win) == ["main"]
    seen = {}

    def preview(d):
        seen["name"] = d.objectName()
        rows = sorted(rows_of(d), key=lambda r: r[1]["index"])
        seen["all_checked"] = all(it.checkState(0) == Qt.CheckState.Checked for it, _e in rows)
        seen["no_split_hidden"] = d.no_split.isHidden()
        d.set_unit(rows[1][1]["unit"], False)
        seen["apply"] = d.apply_button.text()
        return QDialog.DialogCode.Accepted

    run["answer"] = preview
    reg.action("tools.conventions.recognize").trigger()
    assert seen["name"] == "dialog.convention" and seen["all_checked"] and seen["no_split_hidden"]
    assert seen["apply"].startswith("套用（2 項）")
    assert "依慣例辨識：套用了 2 項" in win.statusBar().currentMessage()
    tr = next(t for t, role, _l in s.track_list() if role == "translation")
    assert sum(1 for r in s.rows(0, s.row_count()) if r[1] == tr) == 2
    undo = reg.action("edit.undo")
    assert "依慣例辨識目前歌詞（2 項）" in undo.text()
    undo.trigger()
    assert roles(win) == ["main"]


def test_convention_uses_existing_translation_track(qtbot, language, tmp_path, run):
    win = open_window(qtbot, language, tmp_path)
    s = win.document.session

    def revert_first(d):
        rows = sorted(rows_of(d), key=lambda r: r[1]["index"])
        d.set_unit(rows[0][1]["unit"], True)
        return QDialog.DialogCode.Accepted

    run["answer"] = revert_first
    win.commands.action("tools.conventions.openResults").trigger()
    assert roles(win) == ["main", "translation"]
    run["answer"] = lambda d: QDialog.DialogCode.Accepted
    win.commands.action("tools.conventions.recognize").trigger()
    # 回到原本那條翻譯軌，不另外建新的軌
    assert roles(win) == ["main", "translation"]
    tr = next(t for t, role, _l in s.track_list() if role == "translation")
    assert sum(1 for r in s.rows(0, s.row_count()) if r[1] == tr) == 3


def test_record_follows_an_exported_file(qtbot, language, tmp_path, run):
    from karastella_qt.settings import Settings
    from karastella_studio.export import ExportDialog

    language("zh-Hant-TW")
    # 設定資料夾不放在工作目錄裡（沙箱只讓設定模組寫設定資料夾）
    config = tmp_path / "config"
    work = tmp_path / "work"
    work.mkdir()
    settings = Settings(config)

    def window(path):
        w = build_main_window(config_dir=config, settings=settings)
        qtbot.addWidget(w)
        w.resize(1300, 800)
        w.show()
        w.workdir = type("W", (), {"path": work, "usable": True})()
        w.document.open_path(path)
        qtbot.waitUntil(lambda: not w.document.busy, timeout=10_000)
        return w

    song = work / "song.lrc"
    song.write_text(TEXT, encoding="utf-8")
    win = window(song)

    def revert_first(d):
        rows = sorted(rows_of(d), key=lambda r: r[1]["index"])
        d.set_unit(rows[0][1]["unit"], True)
        return QDialog.DialogCode.Accepted

    run["answer"] = revert_first
    win.commands.action("tools.conventions.openResults").trigger()
    assert len(record_of(win, settings)["reverted"]) == 1
    # 匯出成新檔（還原的那一行寫在主軌）：紀錄複製一份給新檔的鍵
    dlg = ExportDialog(win, win.document)
    qtbot.addWidget(dlg)
    out = work / "exported.lrc"
    dlg.path_edit.setText(str(out))
    dlg.ok.click()
    assert out.exists(), dlg.summary.toPlainText()
    # 開匯出的檔：辨識又會把那一行分到翻譯軌，照紀錄還原回來
    win2 = window(out)
    assert "已依這首記住的設定還原 1 項。" in win2.document.prompt_text.text()
    assert [state for _i, state in win2.document.session.recognition_units()] == ["reverted", "recognized", "recognized"]


def test_convention_lets_you_classify_unrecognized_lines(qtbot, language, tmp_path, run):
    from PySide6.QtWidgets import QComboBox

    # 只有一組同時開始的行、另一種文字：認不出（合成的文字）
    text = "[ti:sample]\n[00:01.00]海を見る\n[00:04.00]山に登る\n[00:04.00]climb\n[00:07.00]空が青い\n[00:10.00]風が吹く\n"
    win = open_window(qtbot, language, tmp_path, text=text)
    seen = {}

    def classify(d):
        boxes = d.findChildren(QComboBox, "recognition.choice")
        seen["boxes"] = len(boxes)
        seen["options"] = [boxes[0].itemText(i) for i in range(boxes[0].count())]
        seen["enabled_before"] = d.apply_button.isEnabled()
        line = next(iter(d.choices))
        d.set_choice(line, ("new", "translation"))
        seen["apply"] = d.apply_button.text()
        return QDialog.DialogCode.Accepted

    run["answer"] = classify
    win.commands.action("tools.conventions.recognize").trigger()
    assert seen["boxes"] == 1 and not seen["enabled_before"]
    assert seen["options"][0] == "留在主軌" and seen["options"][-1] == "假名行"
    assert "翻譯：新的軌" in seen["options"]
    assert seen["apply"].startswith("套用（1 項）")
    assert roles(win) == ["main", "translation"]
    assert "依慣例辨識：套用了 1 項" in win.statusBar().currentMessage()
    win.commands.action("edit.undo").trigger()
    assert roles(win) == ["main"]

    # 選假名行：對不齊 → 放進主行的對不齊整行假名（行從主軌拿掉）
    def as_kana(d):
        d.set_choice(next(iter(d.choices)), ("kana", None))
        return QDialog.DialogCode.Accepted

    run["answer"] = as_kana
    win.commands.action("tools.conventions.recognize").trigger()
    s = win.document.session
    texts = ["".join(u[1] for u in r[7]) for r in s.rows(0, s.row_count()) if r[0] == "main"]
    assert "climb" not in texts and "山に登る" in texts and len(texts) == 4
