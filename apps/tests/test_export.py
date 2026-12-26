"""匯出歌詞與快速匯出（design/dialogs §3、§3.1、§9.3）。"""

import json
import time
from pathlib import Path

import karastella
import pytest
from karastella_qt.settings import Settings
from karastella_studio import export
from karastella_studio.app import build_main_window
from karastella_studio.export import ExportDialog
from PySide6.QtCore import Qt

# 合成的假名（不是歌詞）；CRLF 換行，確認沿用原檔的寫法
LYRICS = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\r\n[00:03.00]<00:03.00>う<00:03.50>え\r\n"


# 每一組都有分句同步的翻譯：中間的時間和主歌詞的某個時間同值（自編的字，不是歌詞）
PHRASES = "".join(
    f"[00:{m:02}.00]<00:{m:02}.00>{a}<00:{m:02}.50>{b}<00:{m + 1:02}.00>\n[00:{m:02}.00]<00:{m:02}.00>前<00:{m:02}.50>後<00:{m + 1:02}.00>\n"
    for m, a, b in zip(range(1, 13, 2), "あいうえおか", "さしすせそた", strict=True)
)


def session(tmp_path, text=LYRICS):
    lrc = tmp_path / "song.lrc"
    lrc.write_bytes(text.encode("utf-8"))
    return karastella.Session.open(str(lrc)), lrc


def test_binding_unedited_shortcut_edits_and_blocks(tmp_path):
    s, lrc = session(tmp_path)
    assert s.unedited and s.export_format == "a2"
    r = s.export()
    assert r["shortcut"] and r["files"][0]["bytes"] == lrc.read_bytes()
    assert r["options"]["newline"] == "crlf" and r["options"]["encoding"] == "utf-8"
    srt = s.export("srt")
    assert not srt["shortcut"] and b"00:00:01,000 --> " in srt["files"][0]["bytes"]
    # 改了之後：寫出的帶著改動
    row = s.rows(0, 1)[0]
    s.select(row[1], row[2], 1)
    s.set_time(1600)
    assert not s.unedited
    assert b"<00:01.60>" in s.export()["files"][0]["bytes"]
    s.undo()
    assert s.unedited
    # 偏移換算進時間後是負值：擋下並說明有幾處
    b, _ = session(tmp_path, "[offset:+5000]\n[00:01.00]あ\n")
    with pytest.raises(karastella.ExportBlocked) as e:
        b.export(offset="apply")
    assert e.value.args[0] == "write.negative_time" and e.value.args[2] >= 1
    assert b.export(offset="keep_tag")["files"]


def open_window(qtbot, language, tmp_path, settings=None):
    language("zh-Hant-TW")
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.show()
    lrc = tmp_path / "song.lrc"
    lrc.write_bytes(LYRICS.encode("utf-8"))
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    win.workdir = type("W", (), {"path": tmp_path, "usable": True})()
    return win, lrc


def test_dialog_defaults_write_and_replace(qtbot, language, tmp_path, monkeypatch):
    win, lrc = open_window(qtbot, language, tmp_path)
    dlg = ExportDialog(win, win.document)
    qtbot.addWidget(dlg)
    assert dlg.fmt() == "a2" and dlg.newline_box.currentData() == "crlf" and dlg.encoding_box.currentData() == "utf-8"
    assert not dlg.offset_box.isEnabled()
    assert "與原檔完全相同" in dlg.summary.toPlainText()
    out = tmp_path / "out" / "x.lrc"
    out.parent.mkdir()
    dlg.path_edit.setText(str(out))
    dlg.ok.click()
    assert out.read_bytes() == lrc.read_bytes()
    assert "已匯出到 x.lrc" in win.statusBar().currentMessage()
    # 已存在：問過才取代；選取消就不寫
    dlg = ExportDialog(win, win.document)
    qtbot.addWidget(dlg)
    dlg.newline_box.setCurrentIndex(dlg.newline_box.findData("lf"))
    dlg.path_edit.setText(str(out))
    monkeypatch.setattr(dlg, "confirm_replace", lambda p: False)
    dlg.ok.click()
    assert out.read_bytes() == lrc.read_bytes()
    monkeypatch.setattr(dlg, "confirm_replace", lambda p: True)
    dlg.ok.click()
    assert b"\r" not in out.read_bytes()
    # 換成 SRT：副檔名跟著換，會失去的列出來
    dlg = ExportDialog(win, win.document)
    qtbot.addWidget(dlg)
    dlg.format_box.setCurrentIndex(dlg.format_box.findData("srt"))
    assert dlg.path_edit.text().endswith("song.srt")
    assert dlg.ok.isEnabled()


def test_quick_export_remembers_and_falls_back(qtbot, language, tmp_path, monkeypatch):
    win, lrc = open_window(qtbot, language, tmp_path)
    reasons = []
    monkeypatch.setattr(export, "export_dialog", lambda w, d, reason="", set_main=None: reasons.append(reason))
    # 第一次：改開對話框
    export.quick_export(win, win.document)
    assert reasons and "尚未匯出" in reasons[-1]
    dlg = ExportDialog(win, win.document)
    qtbot.addWidget(dlg)
    out = tmp_path / "q.lrc"
    dlg.path_edit.setText(str(out))
    dlg.ok.click()
    state = json.loads(win.document.session.quick_export)
    assert state["path"] == "q.lrc" and state["format"] == "a2"
    # 之後：不開對話框，直接寫
    s = win.document.session
    row = s.rows(0, 1)[0]
    win.editing.on_click(row[1], row[2], 1)
    win.commands.action("tag.nudge.plus10").trigger()
    n = len(reasons)
    paths = export.quick_export(win, win.document)
    assert len(reasons) == n and paths == [out] and b"<00:01.51>" in out.read_bytes()
    # 檔案之後被改過：改開對話框並說明
    time.sleep(0.01)
    out.write_bytes(b"[00:00.00]x\n")
    export.quick_export(win, win.document)
    assert "之後已被修改" in reasons[-1]
    # 指定過的翻譯軌之後刪掉了：不默默換成另一條
    out.unlink()
    state["options"]["tracks"] = "track:9999"
    s.set_quick_export(json.dumps(state))
    export.quick_export(win, win.document)
    assert "翻譯軌" in reasons[-1] and not out.exists()


def test_an_existing_translation_file_is_asked_about(qtbot, language, tmp_path, monkeypatch):
    """另存的翻譯檔：已經有同名的檔時先問（dialogs §3.1）；上次快速匯出自己寫的那一份不問。"""
    win, _lrc = open_window(qtbot, language, tmp_path)
    source = Path(__file__).resolve().parents[2] / "tests" / "fixtures" / "recognize" / "simple" / "001-translation.lrc"
    win.document.open_path(source)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    choice = {"translation": "separate"}
    ex = export.Exporter(win, win.document)
    main, result = tmp_path / "t.lrc", ex.run("simple", choice)
    side = export.output_paths(main, result)[1]
    side.write_bytes(b"mine")
    # 對話框：主檔不存在、翻譯檔存在，也要問；取消就都不寫
    dlg = ExportDialog(win, win.document)
    qtbot.addWidget(dlg)
    dlg.path_edit.setText(str(main))
    dlg.outcome = result
    asked = []
    monkeypatch.setattr(dlg, "confirm_replace", lambda paths: asked.append(paths))
    dlg.accept_export()
    assert asked == [[side]] and not main.exists() and side.read_bytes() == b"mine"
    # 快速匯出：自己寫的那一份直接取代；別人改過的改開對話框
    paths, _note = ex.write(main, result)
    ex.remember(paths, "simple", choice)
    reasons = []
    monkeypatch.setattr(export, "export_dialog", lambda w, d, reason="", set_main=None: reasons.append(reason))
    assert export.quick_export(win, win.document) == [main, side] and not reasons
    side.write_bytes(b"edited")
    export.quick_export(win, win.document)
    assert side.name in reasons[-1] and side.read_bytes() == b"edited"


def test_losing_word_times_is_asked_once(qtbot, language, tmp_path, monkeypatch):
    """所選的格式不會保留逐字時間（dialogs §3.1）：匯出前先問，同一份歌詞、同一種格式問過就不再問；快速匯出不默默丟掉。"""
    win, _lrc = open_window(qtbot, language, tmp_path)
    s = win.document.session
    asked, answer = [], [False]
    monkeypatch.setattr(export.plain, "confirm", lambda _p, title, text, act, *_a, **_k: asked.append(text) or answer[0])
    out = tmp_path / "plain.lrc"

    def run(fmt):
        out.unlink(missing_ok=True)
        dlg = ExportDialog(win, win.document)
        qtbot.addWidget(dlg)
        dlg.format_box.setCurrentIndex(dlg.format_box.findData(fmt))
        dlg.path_edit.setText(str(out))
        dlg.main_box.setChecked(True)
        dlg.accept_export()
        return out.exists()

    # 取消：不寫
    assert not run("simple")
    assert len(asked) == 1 and "Simple LRC" in asked[0] and "A2 LRC" in asked[0]
    # 保留得住的格式不問
    assert run("a2") and len(asked) == 1
    # 仍要匯出：寫；同一種格式之後不再問，別種格式另外問
    answer[0] = True
    assert run("simple") and len(asked) == 2
    assert run("simple") and len(asked) == 2
    # 快速匯出：問過的照常直接寫
    reasons = []
    monkeypatch.setattr(export, "export_dialog", lambda w, d, reason="", set_main=None: reasons.append(reason))
    assert export.quick_export(win, win.document) and not reasons
    assert run("srt") and len(asked) == 3
    # 上次匯出時沒有問過（那時還沒有逐字時間、較舊的版本存的）：改開對話框並說明原因，不寫
    for get, put in ((s.last_export, s.set_last_export), (s.quick_export, s.set_quick_export)):
        state = json.loads(get)
        assert state.pop("word_time_lost") is True
        put(json.dumps(state))
    was = out.read_bytes()
    out_time = out.stat().st_mtime_ns
    export.quick_export(win, win.document)
    assert len(reasons) == 1 and "逐字時間" in reasons[0] and (out.read_bytes(), out.stat().st_mtime_ns) == (was, out_time)


def test_characters_the_encoding_cannot_write_are_asked_about(qtbot, language, tmp_path, monkeypatch):
    """Big5 的舊歌詞加了 Big5 沒有的字：匯出前先問；取消就不寫，也可以直接改用 UTF-8。快速匯出不默默寫成「?」，改開對話框。"""
    win, _lrc = open_window(qtbot, language, tmp_path)
    doc, old, out = win.document, tmp_path / "old.lrc", tmp_path / "out.lrc"
    old.write_bytes("[00:01.00]春天的海\n[00:02.00]看天空\n".encode("big5"))
    doc.open_path(old)
    qtbot.waitUntil(lambda: not doc.busy, timeout=10_000)
    asked, answer = [], ["cancel"]
    monkeypatch.setattr(ExportDialog, "confirm_chars", lambda _self, n: asked.append(n) or answer[0])
    monkeypatch.setattr(ExportDialog, "confirm_replace", lambda _self, _p: True)

    def run():
        dlg = ExportDialog(win, doc)
        qtbot.addWidget(dlg)
        assert dlg.encoding_box.currentData() == "big5", "沿用原檔的編碼"
        dlg.path_edit.setText(str(out))
        dlg.main_box.setChecked(True)
        dlg.ok.click()
        return dlg

    # 都寫得出來：不問
    run()
    assert asked == [] and out.read_bytes().decode("big5").startswith("[00:01.00]春天的海")
    before = out.read_bytes()
    row = doc.session.rows(0, 1)[0]
    win.editing.on_click(row[1], row[2], 0)
    qtbot.keyClick(win.document.table, Qt.Key.Key_F2)
    win.textedit.editor.insert("한♡")
    qtbot.keyClick(win.textedit.editor, Qt.Key.Key_Return)
    assert "한♡" in "".join(u[1] for u in doc.session.rows(0, 1)[0][7])
    # 快速匯出：不寫，改開對話框並說明
    reasons = []
    with monkeypatch.context() as m:
        m.setattr(export, "export_dialog", lambda w, d, reason="", set_main=None: reasons.append(reason))
        export.quick_export(win, doc)
    assert len(reasons) == 1 and "big5" in reasons[0] and "1 處" in reasons[0] and out.read_bytes() == before
    # 取消：不寫
    run()
    assert asked == [1] and out.read_bytes() == before
    # 仍要匯出：照寫
    answer[0] = "export"
    run()
    assert out.read_bytes().decode("big5").startswith("[00:01.00]春天的海??")
    # 改用 UTF-8：不必回去找編碼的欄位，字元都在；之後快速匯出也照 UTF-8
    answer[0] = "utf8"
    dlg = run()
    assert dlg.encoding_box.currentData() == "utf-8" and "春天的海한♡" in out.read_text(encoding="utf-8")
    assert export.quick_export(win, doc) and "春天的海한♡" in out.read_text(encoding="utf-8")


@pytest.mark.real_message_boxes
def test_the_question_about_characters(qtbot, language, tmp_path):
    """訊息框寫明編碼、幾處與會變成什麼；三個按鈕，預設與 Esc 是取消。"""
    from PySide6.QtCore import QTimer
    from PySide6.QtWidgets import QApplication

    win, _lrc = open_window(qtbot, language, tmp_path)
    dlg = ExportDialog(win, win.document)
    qtbot.addWidget(dlg)
    got = []

    def press(label):
        def f():
            box = QApplication.activeModalWidget()
            got.append((box.text(), [b.text() for b in box.buttons()], box.defaultButton().text(), box.escapeButton().text()))
            qtbot.wait(700)
            next(b for b in box.buttons() if b.text().startswith(label)).click()

        QTimer.singleShot(100, f)

    for label, want in (("取消", "cancel"), ("仍要匯出", "export"), ("改用 UTF-8", "utf8")):
        press(label)
        assert dlg.confirm_chars(3) == want
    text, buttons, default, escape = got[0]
    assert "utf-8" in text and "3 處" in text and "「?」" in text and len(buttons) == 3 and default == escape == "取消"


def test_what_counts_as_losing_characters():
    """UTF-8、UTF-16 寫得出所有的字（WebVTT 的特殊字元不算在這裡）；其他編碼照個數。"""
    losses = [{"code": "loss.rounding", "count": 5}, {"code": "loss.encoding", "count": 2}]
    assert [export.chars_lost({"losses": losses, "options": {"encoding": e}}) for e in ("big5", "shift_jis", "utf-8", "utf-16le", None)] == [2, 2, 0, 0, 0]
    assert export.chars_lost({"losses": [], "options": {"encoding": "big5"}}) == 0


def test_what_counts_as_losing_word_times():
    """要先問的只有真的寫不出的（dialogs §3.1）：LRC 逐字格式列的只來自空白單位，不問；翻譯行中間的時間寫不出時另外問。"""
    at = {"label": None, "track": 2, "number": 1, "word": None}

    def lost(fmt, *losses):
        return export.word_times_lost(fmt, {"losses": [{"code": c, "count": n, "positions": p} for c, n, p in losses]})

    word, line, inner = ("loss.word_time", 3, [at]), ("loss.pair_time", 2, [at]), ("loss.pair_time", 2, [at, {**at, "word": 2}])
    for fmt in ("a2", "dot", "spec"):
        assert lost(fmt, word) == lost(fmt, word, line) == (0, False)
        assert lost(fmt, word, inner) == (2, True)
    # 字幕格式寫得了逐字時間，但逆序、重疊的時間寫不出：照問
    for fmt in ("simple", "srt", "vtt", "ass", "ext:x:y"):
        assert lost(fmt, word, inner) == (3, False)
        assert lost(fmt, line) == (0, False)
        # 只丟翻譯的：這種格式另存出去留得住時建議另存，留不住的建議換格式
        assert lost(fmt, inner) == (2, fmt in ("vtt", "ass"))


def test_a_paired_translation_that_loses_its_times_is_asked_about(qtbot, language, tmp_path, monkeypatch):
    """翻譯行中間的時間：和主歌詞同值的照寫、不問；對不到的寫不出，先問並建議另存翻譯檔。"""
    win, _lrc = open_window(qtbot, language, tmp_path)
    source = tmp_path / "phrases.lrc"
    source.write_text(PHRASES, encoding="utf-8")
    win.document.open_path(source)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    s = win.document.session
    asked = []
    monkeypatch.setattr(export.plain, "confirm", lambda _p, title, text, act, *_a, **_k: asked.append(text) or False)
    out = tmp_path / "out.lrc"

    def run():
        dlg = ExportDialog(win, win.document)
        qtbot.addWidget(dlg)
        dlg.format_box.setCurrentIndex(dlg.format_box.findData("a2"))
        dlg.path_edit.setText(str(out))
        dlg.main_box.setChecked(True)
        dlg.accept_export()

    # 整首提早 100 毫秒：翻譯中間的時間跟著走，照寫
    parts = {k: True for k in ("units", "heads", "ends", "readings", "translation", "romanization", "simultaneous")}
    s.transform_commit(s.transform_plan("all", "shift", -100.0, parts=parts, audio_ms=None)["revision"])
    run()
    assert not asked and "[00:00.90]<00:00.90>前<00:01.40>後<00:01.90>" in out.read_text(encoding="utf-8")
    out.unlink()
    # 只動翻譯行中間的那一個：對不到主歌詞的時間，寫不出
    row = next(r for r in s.rows(0, s.row_count()) if r[0] == "translation")
    s.select(row[1], row[2], 1)
    s.set_time(1430)
    run()
    assert len(asked) == 1 and "另存翻譯檔" in asked[0] and not out.exists()


def test_notices_name_the_output_file(qtbot, language, tmp_path):
    """提示寫檔名與編碼的名稱，不寫「第 0 個檔」與內部代號。"""
    win, _lrc = open_window(qtbot, language, tmp_path)
    ex = export.Exporter(win, win.document)
    result = dict(ex.run("a2", {}))
    result["notices"] = json.dumps([{"code": "export.reopen_encoding", "args": {"file": 0, "detected": "shift_jis"}}])
    line = ex.summary(result, str(tmp_path / "out.lrc"))[-1]
    assert "out.lrc" in line and "日文（Shift_JIS）" in line and "shift_jis" not in line
    # 還沒有位置時寫「未命名」；另存的翻譯檔寫它自己的檔名
    assert "未命名.lrc" in ex.summary(result)[-1]
    result["files"] = [*result["files"], {"suffix": "translation", "ext": "lrc", "bytes": b""}]
    result["notices"] = json.dumps([{"code": "export.reopen_unknown", "args": {"file": 1}}])
    assert "out.translation.lrc" in ex.summary(result, str(tmp_path / "out.lrc"))[-1]


def test_options_are_named_and_locked_by_format(qtbot, language, tmp_path):
    """隨格式的細節（dialogs §3.1）：WebVTT 只有 UTF-8；字幕格式只能換算偏移、同一個 cue 時一律摺；ASS 叫事件；SRT 的ルビ是
    括號內嵌；點毫秒沒有「0」位；仕様書的副檔名跟著內容，自己取成 .kra 時提示。"""
    win, _lrc = open_window(qtbot, language, tmp_path)
    dlg = ExportDialog(win, win.document)
    qtbot.addWidget(dlg)

    def pick(fmt):
        dlg.format_box.setCurrentIndex(dlg.format_box.findData(fmt))

    def text(box, key):
        return box.itemText(box.findData(key))

    pick("vtt")
    assert dlg.encoding_box.currentData() == "utf-8" and not dlg.encoding_box.isEnabled()
    assert not dlg.offset_box.isEnabled() and dlg.choice()["offset"] == "apply"
    layout, fold = dlg.extra["subtitle_layout"], dlg.extra["dual_fold"]
    dlg.reading_box.setCurrentIndex(dlg.reading_box.findData("dual_line"))
    layout.setCurrentIndex(layout.findData("same"))
    assert fold.isChecked() and not fold.isEnabled() and "一律摺疊" in fold.text()
    layout.setCurrentIndex(layout.findData("separate"))
    assert fold.isEnabled() and "一律摺疊" not in fold.text()
    # 沒有行內的翻譯、也不輸出雙行讀音：「翻譯與假名行」沒有作用
    dlg.reading_box.setCurrentIndex(dlg.reading_box.findData("none"))
    dlg.translation_box.setCurrentIndex(dlg.translation_box.findData("none"))
    assert not layout.isEnabled()
    pick("ass")
    assert text(layout, "same") == "同一個事件" and dlg.encoding_box.isEnabled()
    pick("srt")
    assert "括號內嵌" in text(dlg.reading_box, "ruby")
    pick("dot")
    zero = dlg.decimals_box.findData("0")
    assert not dlg.decimals_box.model().item(zero).isEnabled() and text(dlg.reading_box, "ruby") == "ルビ"
    assert "[offset:]" in text(dlg.offset_box, "keep_tag")
    pick("spec")
    assert "@Offset" in text(dlg.offset_box, "keep_tag")
    ext = "." + dlg.outcome["files"][0]["ext"]
    assert dlg.path_edit.text().endswith(ext)
    # 自己取的檔名不動；行頭型取成 .kra 時提示
    dlg.path_edit.setText(str(tmp_path / "mine.kra"))
    dlg.refresh()
    assert dlg.path_edit.text().endswith("mine.kra")
    assert ("副檔名" in dlg.summary.toPlainText()) == (ext != ".kra")


def test_one_of_two_translation_tracks_can_be_exported(qtbot, language, tmp_path):
    """有兩條翻譯軌：「要輸出的軌」多出每一條各自的選項；選了只寫那一條。只有一條時不列。"""
    win, _lrc = open_window(qtbot, language, tmp_path)
    s = win.document.session
    main = next(r for r in s.rows(0, s.row_count()) if r[0] == "main")
    ids = []
    for name, text in (("甲", "one"), ("乙", "two")):
        tid, _cs = s.add_track("translation", name=name)
        s.add_pair_line(tid, main[2], text)
        ids.append(tid)
        dlg = ExportDialog(win, win.document)
        qtbot.addWidget(dlg)
        extra = [dlg.tracks_box.itemData(i) for i in range(dlg.tracks_box.count()) if str(dlg.tracks_box.itemData(i)).startswith("track:")]
        assert extra == ([] if len(ids) == 1 else [f"track:{t}" for t in ids])
    dlg.format_box.setCurrentIndex(dlg.format_box.findData("srt"))
    assert "乙" in dlg.tracks_box.itemText(dlg.tracks_box.findData(f"track:{ids[1]}"))
    dlg.tracks_box.setCurrentIndex(dlg.tracks_box.findData(f"track:{ids[1]}"))
    text = bytes(dlg.outcome["files"][0]["bytes"]).decode("utf-8")
    assert "two" in text and "one" not in text


def test_records_follow_the_new_file_and_project_keeps_quick_export(qtbot, language, tmp_path):
    settings = Settings(tmp_path / "config")
    win, lrc = open_window(qtbot, language, tmp_path, settings)
    sha, fmt, enc = win.document.session.source_key
    settings.remember("lyrics", {"sha256": sha, "format": fmt, "encoding": enc}, {"no_split": True})
    # 改一下（不是原檔位元組捷徑）再匯出：紀錄複製一份給新檔的鍵
    s = win.document.session
    row = s.rows(0, 1)[0]
    win.editing.on_click(row[1], row[2], 1)
    win.commands.action("tag.nudge.plus10").trigger()
    dlg = ExportDialog(win, win.document)
    qtbot.addWidget(dlg)
    out = tmp_path / "r.lrc"
    dlg.path_edit.setText(str(out))
    dlg.ok.click()
    import hashlib

    new = {"sha256": hashlib.sha256(out.read_bytes()).hexdigest(), "format": "a2", "encoding": "utf-8"}
    assert settings.record("lyrics", new) == {"no_split": True}
    assert settings.record("lyrics", {"sha256": sha, "format": fmt, "encoding": enc}) == {"no_split": True}
    # 存專案再開：快速匯出的紀錄還在
    proj = tmp_path / "p.ktnproj"
    assert win.document._save_to(proj)
    back = karastella.Session.open(str(proj), workdir=str(tmp_path))
    assert json.loads(back.quick_export)["path"] == "r.lrc"
    assert Path(tmp_path / "r.lrc").exists()


def test_dialog_writes_stakes_as_temporary_tags_when_asked(qtbot, language, tmp_path):
    """「把樁寫成暫存標籤」（暫定，PV-141）預設關；打開時沒有時間的單位寫成 99:59.99，只在逐字的 LRC 能選。"""
    win, _lrc = open_window(qtbot, language, tmp_path)
    s = win.document.session
    r = s.rows(0, 1)[0]
    # 「い」的時間清掉＝原文的樁
    win.editing.on_click(r[1], r[2], 1)
    win.commands.action("tag.clear").trigger()
    dlg = ExportDialog(win, win.document)
    qtbot.addWidget(dlg)
    assert dlg.stake_box.isEnabled() and not dlg.stake_box.isChecked()
    out = tmp_path / "out" / "x.lrc"
    out.parent.mkdir()
    dlg.path_edit.setText(str(out))
    dlg.stake_box.setChecked(True)
    dlg.ok.click()
    text = out.read_text(encoding="utf-8")
    assert "<99:59.99>い" in text, text
    # 換成 SRT：不能選
    dlg = ExportDialog(win, win.document)
    qtbot.addWidget(dlg)
    dlg.format_box.setCurrentIndex(dlg.format_box.findData("srt"))
    assert not dlg.stake_box.isEnabled()
    # 重開：認回成沒有時間的單位
    back = karastella.Session.open(str(out))
    units = back.rows(0, 1)[0][7]
    assert [u[1] for u in units] == ["あ", "い"] and units[1][2] is None


def test_dialog_has_reading_translation_and_decimals(qtbot, language, tmp_path):
    """讀音、翻譯、要輸出的軌、小數位數、演唱者前綴、行尾守護空格都在對話框裡（dialogs §3.1）；
    預設照核心算的；只在這個格式有作用的才能選；選的值傳給核心。"""
    win, _lrc = open_window(qtbot, language, tmp_path)
    dlg = ExportDialog(win, win.document)
    qtbot.addWidget(dlg)
    o = dlg.outcome["options"]
    assert dlg.reading_box.currentData() == o["reading"] and dlg.decimals_box.currentData() == o["decimals"]
    assert dlg.decimals_box.isEnabled() and dlg.guard_box.isEnabled()
    dlg.reading_box.setCurrentIndex(dlg.reading_box.findData("dual_line"))
    dlg.decimals_box.setCurrentIndex(dlg.decimals_box.findData("3"))
    dlg.guard_box.setChecked(True)
    c = dlg.choice()
    assert (c["reading"], c["decimals"], c["guard_space"]) == ("dual_line", "3", True)
    o = dlg.outcome["options"]
    assert (o["reading"], o["decimals"], o["guard_space"]) == ("dual_line", "3", True)
    # 三位小數照選的寫
    out = tmp_path / "out" / "x.lrc"
    out.parent.mkdir()
    dlg.path_edit.setText(str(out))
    dlg.ok.click()
    assert "[00:01.000]" in out.read_text(encoding="utf-8")
    # 翻譯不輸出時，要輸出的軌不能選；SRT 沒有小數位數與行尾守護空格
    dlg = ExportDialog(win, win.document)
    qtbot.addWidget(dlg)
    dlg.translation_box.setCurrentIndex(dlg.translation_box.findData("none"))
    assert not dlg.tracks_box.isEnabled() and "tracks" not in dlg.choice()
    dlg.format_box.setCurrentIndex(dlg.format_box.findData("srt"))
    assert not dlg.decimals_box.isEnabled() and not dlg.guard_box.isEnabled()
    assert "decimals" not in dlg.choice() and "guard_space" not in dlg.choice()


def test_main_output_presets_and_copies(qtbot, language, tmp_path, monkeypatch):
    """（主要輸出）與（預設組三行式）、G-5 C（新文件不預選）。"""
    # 匯出成 SRT 不保留逐字時間：答「仍要匯出」
    monkeypatch.setattr(export.plain, "confirm", lambda *_a, **_k: True)
    win, _lrc = open_window(qtbot, language, tmp_path)
    label = win.output_label
    assert label.text() == "尚未設定輸出"
    keys = lambda cid: [k.toString() for k in win.commands.action(cid).shortcuts()]  # noqa: E731
    assert keys("file.quickExport") == ["Ctrl+E"] and keys("file.export") == ["Ctrl+Shift+E"]
    # 第一次：還沒有主要輸出 → 預設勾「設為主要輸出」；預設組不預選
    dlg = ExportDialog(win, win.document)
    qtbot.addWidget(dlg)
    assert dlg.main_box.isChecked() and dlg.preset_box.currentData() is None
    dlg.preset_box.setCurrentIndex(dlg.preset_box.findData("three_line"))
    assert dlg.fmt() == "dot" and dlg.reading_box.currentData() == "dual_line"
    assert dlg.decimals_box.currentData() == "3" and dlg.translation_box.currentData() == "inline"
    main = tmp_path / "main.lrc"
    dlg.path_edit.setText(str(main))
    dlg.ok.click()
    assert main.is_file() and label.text() == "輸出：main.lrc・三行式"
    # 匯出副本：不改主要輸出
    dlg = ExportDialog(win, win.document)
    qtbot.addWidget(dlg)
    assert not dlg.main_box.isChecked()
    dlg.format_box.setCurrentIndex(dlg.format_box.findData("srt"))
    dlg.path_edit.setText(str(tmp_path / "copy.srt"))
    dlg.ok.click()
    assert (tmp_path / "copy.srt").is_file() and label.text() == "輸出：main.lrc・三行式"
    # 匯出（Ctrl+E）＝寫到主要輸出，不開對話框
    main.unlink()
    win.commands.action("file.quickExport").trigger()
    assert main.is_file() and "已匯出到 main.lrc" in win.statusBar().currentMessage()


def test_format_dependent_options(qtbot, language, tmp_path):
    """隨格式出現的選項（design/dialogs §3.1；PV-359）：不適用的藏起來、不送給核心；核心收得下。"""
    win, _lrc = open_window(qtbot, language, tmp_path)
    dlg = ExportDialog(win, win.document)
    qtbot.addWidget(dlg)
    dlg.show()

    def shown():
        return {k for k, w in dlg.extra.items() if w.isVisibleTo(dlg)}

    def pick(fmt):
        dlg.format_box.setCurrentIndex(dlg.format_box.findData(fmt))
        assert dlg.fmt() == fmt

    # A2：LRC 系列只有行尾空白（＋雙行冗餘摺疊）；沒有同時歌詞軌就不出現
    pick("a2")
    assert shown() == {"trailing_space", "dual_fold"}
    c = dlg.choice()
    assert c["trailing_space"] == "keep" and "subtitle_layout" not in c and "simultaneous" not in c
    # 雙行冗餘摺疊只在輸出雙行時能改
    dlg.reading_box.setCurrentIndex(dlg.reading_box.findData("ruby"))
    assert not dlg.extra["dual_fold"].isEnabled() and "dual_fold" not in dlg.choice()
    dlg.reading_box.setCurrentIndex(dlg.reading_box.findData("dual_line"))
    assert dlg.extra["dual_fold"].isEnabled() and "dual_fold" in dlg.choice()
    # SRT：括號內嵌固定勾、字幕格式的幾項
    pick("srt")
    assert shown() == {"reading_bracket", "dual_fold", "subtitle_layout", "fix_player", "emphasis_bold"}
    assert dlg.extra["reading_bracket"].isChecked() and not dlg.extra["reading_bracket"].isEnabled()
    # WebVTT 多語言標記；ASS 多樣式與卡拉 OK 效果
    pick("vtt")
    assert "lang_tags" in shown() and "ass_styles" not in shown()
    pick("ass")
    assert {"ass_styles", "ass_karaoke"} <= shown() and "lang_tags" not in shown()
    dlg.extra["ass_karaoke"].setCurrentIndex(dlg.extra["ass_karaoke"].findData("k"))
    dlg.extra["emphasis_bold"].setChecked(True)
    c = dlg.choice()
    assert c["ass_karaoke"] == "k" and c["emphasis_bold"] is True
    # 核心收得下（選項照用）
    r = win.document.session.export("ass", **c)
    assert r["options"]["ass_karaoke"] == "k" and r["files"][0]["bytes"]
    assert rb"\k" in r["files"][0]["bytes"]


def test_three_layers_load_and_store_habit(qtbot, language, tmp_path, monkeypatch):
    """一開始帶入這個專案上次匯出的選擇 ＞ 原檔的寫法 ＞ 慣用輸出設定；
    預設組的「慣用輸出設定」只換對話框裡的值；「儲存為慣用設定…」先列出將變更的項目、按「儲存」才寫進設定。"""
    # 匯出成 SRT 不保留逐字時間：答「仍要匯出」
    monkeypatch.setattr(export.plain, "confirm", lambda *_a, **_k: True)
    settings = Settings(tmp_path / "config")
    win, _lrc = open_window(qtbot, language, tmp_path, settings)
    s = win.document.session
    assert s.last_export is None
    dlg = ExportDialog(win, win.document)
    qtbot.addWidget(dlg)
    # 預設組：（不套用）、慣用輸出設定、分隔線、三行式；「儲存為慣用設定…」沒有助記符（PV-412）
    assert dlg.preset_box.itemData(1) == export.HABIT and dlg.preset_box.itemData(3) == "three_line"
    assert "&" not in dlg.store_button.text() and "上次匯出的選擇 ＞ 原檔的寫法 ＞ 慣用輸出設定" in dlg.layers_note.text()
    # 第二層：原檔是 CRLF
    assert dlg.fmt() == "a2" and dlg.newline_box.currentData() == "crlf"
    dlg.main_box.setChecked(False)
    dlg.format_box.setCurrentIndex(dlg.format_box.findData("srt"))
    dlg.newline_box.setCurrentIndex(dlg.newline_box.findData("lf"))
    dlg.path_edit.setText(str(tmp_path / "copy.srt"))
    dlg.ok.click()
    last = json.loads(s.last_export)
    assert last["format"] == "srt" and last["options"]["newline"] == "lf" and "stake_tags" not in last["options"]
    assert not s.dirty
    # 第一層：這個專案上次匯出的選擇（沒設主要輸出也記）
    dlg = ExportDialog(win, win.document)
    qtbot.addWidget(dlg)
    assert dlg.fmt() == "srt" and dlg.newline_box.currentData() == "lf" and dlg.reading_box.currentData() == "none"
    # 換成別種格式：上次的選擇當成算出的預設（換行照用）
    dlg.format_box.setCurrentIndex(dlg.format_box.findData("a2"))
    assert dlg.newline_box.currentData() == "lf"
    # 慣用輸出設定：只換對話框裡的值
    assert settings.save({"output.newline": "cr", "output.encoding": "utf-16le"}).ok
    dlg.preset_box.setCurrentIndex(dlg.preset_box.findData(export.HABIT))
    assert dlg.fmt() == "a2" and dlg.newline_box.currentData() == "cr" and dlg.encoding_box.currentData() == "utf-16le"
    assert settings.load().get("output.newline") == "cr"
    # 存成慣用設定：列出會改的；取消就不寫
    dlg.format_box.setCurrentIndex(dlg.format_box.findData("srt"))
    dlg.newline_box.setCurrentIndex(dlg.newline_box.findData("crlf"))
    changes, lines = dlg.habit_changes()
    assert changes["output.format"] == "srt" and changes["output.newline"] == "crlf"
    assert "換行：CR → CRLF" in lines and "格式：A2 LRC → SRT" in lines
    # 讀音：SRT 的ルビ本來就對映成不輸出，一樣就不列
    assert "output.reading_output" not in changes
    asked = []
    dlg._ask = lambda box: asked.append(box.informativeText()) or False
    dlg.store_habit()
    assert "將變更的項目：" in asked[0] and "　換行：CR → CRLF" in asked[0]
    assert settings.load().get("output.newline") == "cr"
    dlg._ask = lambda box: True
    dlg.store_habit()
    loaded = settings.load()
    assert loaded.get("output.newline") == "crlf" and loaded.get("output.format") == "srt"
    assert "已儲存為慣用輸出設定" in dlg.summary.toPlainText()
    # 再存一次：已經一樣，不問
    dlg._ask = lambda box: pytest.fail("不該再問")
    dlg.store_habit()
    assert "已與目前相同" in dlg.summary.toPlainText()


def test_only_what_the_user_changed_carries_over_to_another_format(qtbot, language, tmp_path):
    """換格式匯出：前一種格式的預設不帶過去。先匯出 ASS（預設雙行）再匯出 LRC，每一行只寫一次；先匯出 SRT（預設不輸出讀音）
    再匯出 LRC，讀音還在。使用者自己改過的照樣帶過去。"""
    win, _lrc = open_window(qtbot, language, tmp_path)
    doc = win.document
    src = tmp_path / "two.lrc"
    src.write_text("[00:01.00]<00:01.00>春<00:01.50>の<00:02.00>\n[00:03.00]<00:03.00>か<00:03.50>き<00:04.00>\n@Ruby1=春,はる\n", encoding="utf-8")
    doc.open_path(src)
    qtbot.waitUntil(lambda: not doc.busy, timeout=10_000)

    def export_as(fmt, name, **change):
        out = tmp_path / name
        dlg = ExportDialog(win, doc)
        qtbot.addWidget(dlg)
        dlg.format_box.setCurrentIndex(dlg.format_box.findData(fmt))
        for box, value in change.items():
            w = getattr(dlg, box)
            w.setCurrentIndex(w.findData(value))
        dlg.path_edit.setText(str(out))
        dlg.main_box.setChecked(False)
        dlg.confirm_replace = lambda _p: True
        dlg.ex.agreed = lambda _fmt: True
        dlg.ok.click()
        return dlg, out.read_text(encoding="utf-8-sig") if dlg.encoding_box.currentData() == "utf-8" else out.read_bytes().decode("shift_jis")

    _dlg, first = export_as("a2", "first.lrc")
    for fmt, name in (("ass", "x.ass"), ("srt", "x.srt"), ("vtt", "x.vtt")):
        export_as(fmt, name)
        dlg, text = export_as("a2", "again.lrc")
        assert dlg.reading_box.currentData() == "ruby" and text == first, fmt
        assert text.count("[00:01.00]") == 1 and "@Ruby1=春,はる" in text
    # 使用者在 ASS 改成不輸出讀音、改了編碼：帶到 LRC
    export_as("ass", "x.ass", reading_box="none", encoding_box="shift_jis")
    dlg, text = export_as("a2", "again.lrc")
    assert dlg.reading_box.currentData() == "none" and dlg.encoding_box.currentData() == "shift_jis" and "@Ruby" not in text


def test_the_offset_a_subtitle_must_apply_is_not_carried_to_lrc(qtbot, language, tmp_path):
    """字幕沒有偏移標籤，一律換算進時間：那不算改過的選項，之後匯出 LRC 時偏移標籤與每個時間都照舊。"""
    win, _lrc = open_window(qtbot, language, tmp_path)
    doc = win.document
    src = tmp_path / "offset.lrc"
    text = "[offset:500]\n[00:01.00]<00:01.00>春<00:01.50>の<00:02.00>\n[00:03.00]<00:03.00>か<00:03.50>き<00:04.00>\n"
    src.write_bytes(text.encode())
    doc.open_path(src)
    qtbot.waitUntil(lambda: not doc.busy, timeout=10_000)
    for fmt in ("ass", "srt", "vtt", "a2"):
        dlg = ExportDialog(win, doc)
        qtbot.addWidget(dlg)
        dlg.format_box.setCurrentIndex(dlg.format_box.findData(fmt))
        out = tmp_path / f"x-{fmt}.txt"
        dlg.path_edit.setText(str(out))
        dlg.main_box.setChecked(False)
        dlg.confirm_replace = lambda _p: True
        dlg.ex.agreed = lambda _fmt: True
        dlg.ok.click()
        assert out.exists(), fmt
        again = ExportDialog(win, doc)
        qtbot.addWidget(again)
        again.format_box.setCurrentIndex(again.format_box.findData("a2"))
        assert again.offset_box.currentData() == "keep_tag", fmt
    assert out.read_bytes().decode("utf-8-sig") == text


def test_carry_last_keeps_only_the_differences():
    last = {"format": "ass", "options": {"reading": "dual_line", "encoding": "big5", "decimals": 2, "newline": "crlf"}}
    before = {"reading": "dual_line", "encoding": "utf-8", "decimals": "2", "newline": "crlf"}
    assert export.carry_last(last, "a2", {"reading": "ruby"}, before) == {"encoding": "big5"}
    # 同一種格式全部照用；不知道那種格式的預設時照舊
    assert export.carry_last(last, "ass", {}, {}) == last["options"]
    assert export.carry_last(last, "a2", {"reading": "ruby"}) == last["options"]
