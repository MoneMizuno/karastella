"""開檔與歌詞表（studio-ui §1.7、§1.9）：讀得出、列與單位、提示列、失敗的說明、工作目錄外。"""

import json
from pathlib import Path

import karastella
import pytest
from karastella_qt.texts import code_text, time_text
from karastella_studio.app import build_main_window

ROOT = Path(__file__).resolve().parents[2]
# 合成樣本（不是歌詞）：同時間的第二行是翻譯
SAMPLE = ROOT / "tests" / "fixtures" / "recognize" / "simple" / "001-translation.lrc"


def test_session_rows_and_workdir(tmp_path):
    s = karastella.Session.open(str(SAMPLE))
    assert s.format == "simple" and s.outside_workdir
    n = s.row_count()
    rows = s.rows(0, n)
    assert len(rows) == n and n > 0
    kind, track, line, number, label, head, singers, units, raw, reading, end = rows[0]
    assert kind == "main" and number == 1 and label is None
    assert units and all(len(u) == 5 for u in units)
    assert any(r[0] == "translation" and r[4][0] == "translation" for r in rows)
    assert s.rows(n, n + 5) == []
    # 工作目錄裡的檔不是唯讀
    inside = tmp_path / "a.lrc"
    inside.write_bytes(SAMPLE.read_bytes())
    assert not karastella.Session.open(str(inside), workdir=str(tmp_path)).outside_workdir


def test_open_failures_are_classified(tmp_path):
    with pytest.raises(karastella.OpenFailed) as e:
        karastella.Session.open(str(tmp_path / "missing.lrc"))
    assert e.value.args[0] == "io" and e.value.args[1] == "io.not_found"
    junk = tmp_path / "junk.bin"
    junk.write_bytes(bytes(range(256)) * 4)
    with pytest.raises(karastella.OpenFailed) as e:
        karastella.Session.open(str(junk))
    assert e.value.args[0] == "unknown"
    assert any(d["code"] == "format.unknown" for d in json.loads(e.value.args[2]))
    with pytest.raises(karastella.OpenFailed) as e:
        karastella.Session.open(str(SAMPLE), format="nope")
    assert e.value.args[0] == "usage"
    # 指定格式與編碼
    assert karastella.Session.open(str(SAMPLE), format="a2", encoding="utf-8").format == "a2"


def test_texts(language):
    language("zh-Hant-TW")
    assert time_text(83_456) == "01:23.456"
    assert time_text(-500) == "-00:00.500"
    assert time_text(3_723_004) == "1:02:03.004"
    assert code_text("io.not_found", {"path": "x.lrc"}).count("x.lrc") == 1
    # 選句參數：有那個值的一句就用它，沒有就退回代碼本身的一句
    assert code_text("cue.bad_timing", {"missing": "start"}) != code_text("cue.bad_timing", {})
    assert code_text("cue.bad_timing", {"missing": "nope"}) == code_text("cue.bad_timing", {})
    assert code_text("ext.someone.custom") == "ext.someone.custom"
    # 句子要的數字少了：用短名，不留空格
    # 編碼、格式、播放器寫名稱，不寫內部代號；不認得的照原樣
    assert "日文（Shift_JIS）" in code_text("text.encoding_guessed", {"encoding": "shift_jis", "basis": "statistics"})
    other = code_text("export.reopen_other_format", {"file": "song.vtt", "format": "vtt"})
    assert "song.vtt" in other and "WebVTT" in other
    assert "foobar2000" in code_text("ipc.timeout", {"player": "fb2k"})
    assert "ext:x:y" in code_text("export.reopen_other_format", {"file": "a", "format": "ext:x:y"})
    assert code_text("limit.file_size", {"path": "x.lrc"}) == "檔案過大"
    assert code_text("limit.file_size", {"limit": 64 << 20, "actual": 96 << 20}) == "檔案過大（96.00 MiB，上限 64.00 MiB）。"


def wait_open(qtbot, win):
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)


def test_open_shows_rows_prompt_and_title(qtbot):
    win = build_main_window()
    qtbot.addWidget(win)
    doc = win.document
    assert doc.table.empty.isVisibleTo(doc.table)
    doc.open_path(SAMPLE)
    wait_open(qtbot, win)
    assert doc.table.model().rowCount() == doc.session.row_count() > 0
    assert not doc.table.empty.isVisibleTo(doc.table)
    assert SAMPLE.name in win.windowTitle()
    # 工作目錄外：唯讀
    assert doc.session.outside_workdir
    assert doc.prompt.isVisibleTo(win) and doc.prompt_text.text()
    assert "SIMPLE" in doc.format_label.text()
    # 歌詞表不可編輯、輸入法關閉（studio-ui §1.8）
    idx = doc.table.model().index(0, 3)
    from PySide6.QtCore import Qt

    assert not (doc.table.model().flags(idx) & Qt.ItemFlag.ItemIsEditable)
    assert doc.table.inputMethodQuery(Qt.InputMethodQuery.ImEnabled) is False
    doc.close()
    assert doc.table.model().rowCount() == 0 and not doc.prompt.isVisibleTo(win)


def test_open_failure_is_shown(qtbot, tmp_path, language):
    language("zh-Hant-TW")
    from PySide6.QtCore import QTimer
    from PySide6.QtWidgets import QApplication, QMessageBox

    win = build_main_window()
    qtbot.addWidget(win)
    seen = {}

    def press():
        box = QApplication.activeModalWidget()
        if not isinstance(box, QMessageBox):
            QTimer.singleShot(50, press)
            return
        seen["text"] = box.text()
        box.accept()

    QTimer.singleShot(50, press)
    missing = tmp_path / "missing.lrc"
    win.document.open_path(missing)
    qtbot.waitUntil(lambda: "text" in seen, timeout=10_000)
    assert seen["text"] == code_text("io.not_found", {"path": str(missing)})
    assert str(missing) in seen["text"] and seen["text"] != "io.not_found"
    assert win.document.session.row_count() == 0


def test_prompt_suggests_prefix_recognition(tmp_path, language):
    """前綴辨識關著、很多行開頭像「名字：」：提示列建議打開。合成的歌詞。
    前綴辨識預設開：這個提示只在你自己關掉時出現。"""
    from karastella_studio.document import summary_text

    language("zh-Hant-TW")
    text = "".join(f"[00:0{i}.00]<00:0{i}.00>A：<00:0{i}.20>あ<00:0{i}.50>\n" for i in range(1, 5))
    p = tmp_path / "p.lrc"
    p.write_text(text, encoding="utf-8")
    # 前綴辨識 預設開（ir-reference §12.8）：你自己關掉時才會出現這個提示
    conf = tmp_path / "conf"
    conf.mkdir()
    (conf / "karastella.toml").write_text("[conventions]\nrecognize_prefix = false\n", encoding="utf-8")
    s = karastella.Session.open(str(p), config_dir=str(conf))
    sm = s.recognition_summary()
    assert (sm["prefix_like"], sm["lyric_lines"]) == (4, 4)
    # 預設（開）：「A：」辨識成演唱者，不提示
    on = karastella.Session.open(str(p)).recognition_summary()
    assert on["prefix_like"] == 0 and "名字" not in summary_text(on)
    assert "開頭類似「名字：」" in summary_text(sm)
    # 少數幾行不提示
    sm2 = dict(sm, prefix_like=2, lyric_lines=40)
    assert "名字" not in summary_text(sm2)
