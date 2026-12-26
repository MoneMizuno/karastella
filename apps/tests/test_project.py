"""專案檔的存與讀（project-format）：存讀一致、只寫工作目錄、壞檔的說明、Studio 的儲存。"""

import struct
import wave
import zipfile
from pathlib import Path

import karastella
import pytest
from karastella_qt.texts import code_text
from karastella_qt.workdir import Workdir
from karastella_studio.app import build_main_window

ROOT = Path(__file__).resolve().parents[2]
# 合成樣本（不是歌詞）：同時間的第二行是翻譯
SAMPLE = ROOT / "tests" / "fixtures" / "recognize" / "simple" / "001-translation.lrc"


def test_save_and_reopen_is_identical(tmp_path):
    s = karastella.Session.open(str(SAMPLE))
    s.set_reading_display("dual_line")
    target = tmp_path / "song.ktnproj"
    s.save(str(target), str(tmp_path))
    assert s.path == target and not s.outside_workdir and not s.dirty
    with zipfile.ZipFile(target) as z:
        names = set(z.namelist())
    assert "project.json" in names and any(n.startswith("source/") for n in names)
    back = karastella.Session.open(str(target), workdir=str(tmp_path))
    assert back.format == "simple" and back.reading_display == "dual_line"
    assert back.rows(0, back.row_count()) == s.rows(0, s.row_count())
    assert not back.outside_workdir and back.read_only is None and back.would_drop() == []


def test_save_only_inside_the_workdir(tmp_path):
    s = karastella.Session.open(str(SAMPLE))
    work = tmp_path / "work"
    work.mkdir()
    with pytest.raises(karastella.SaveFailed) as e:
        s.save(str(tmp_path / "outside.ktnproj"), str(work))
    assert e.value.args[0] == "io.sandbox_denied"
    assert not (tmp_path / "outside.ktnproj").exists()


def test_broken_projects_are_explained(tmp_path):
    junk = tmp_path / "junk.ktnproj"
    junk.write_bytes(b"PK\x03\x04 not really a zip")
    with pytest.raises(karastella.OpenFailed) as e:
        karastella.Session.open(str(junk))
    assert e.value.args[:2] == ("read", "project.bad_container")
    other = tmp_path / "other.ktnproj"
    with zipfile.ZipFile(other, "w") as z:
        z.writestr("project.json", '{"format": "something-else"}')
    with pytest.raises(karastella.OpenFailed) as e:
        karastella.Session.open(str(other))
    assert e.value.args[:2] == ("read", "project.bad_json")


def test_studio_saves_into_the_workdir(qtbot, tmp_path, language):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.workdir = Workdir(tmp_path, "ok")
    doc = win.document
    doc.open_path(SAMPLE)
    qtbot.waitUntil(lambda: not doc.busy, timeout=10_000)
    target = tmp_path / "sample.ktnproj"
    assert doc._save_to(target)
    assert target.is_file() and "sample.ktnproj" in win.windowTitle()
    # 存過之後「儲存專案」直接存回同一個檔（不再問位置）
    before = target.stat().st_mtime_ns
    assert doc.save()
    assert target.stat().st_mtime_ns >= before
    # 再開：同樣的列
    doc.open_path(target)
    qtbot.waitUntil(lambda: not doc.busy, timeout=10_000)
    assert doc.session.path == target and doc.table.model().rowCount() > 0


@pytest.mark.real_message_boxes
def test_studio_refuses_without_a_workdir(qtbot, tmp_path, language):
    from PySide6.QtCore import QTimer
    from PySide6.QtWidgets import QApplication, QMessageBox

    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.workdir = Workdir(None, "unset")
    seen = {}

    def press():
        box = QApplication.activeModalWidget()
        if not isinstance(box, QMessageBox):
            QTimer.singleShot(50, press)
            return
        seen["text"] = box.text()
        box.accept()

    QTimer.singleShot(50, press)
    assert not win.document._save_to(tmp_path / "x.ktnproj")
    assert "工作目錄" in seen["text"]
    assert not (tmp_path / "x.ktnproj").exists()
    assert code_text("io.sandbox_denied", {"path": "p"}) != "io.sandbox_denied"


def test_newer_projects_open_read_only(tmp_path):
    import json

    s = karastella.Session.open(str(SAMPLE))
    target = tmp_path / "song.ktnproj"
    s.save(str(target), str(tmp_path))
    # 手工做一份「較新版本存的」專案檔：format_version 加大、lyric 多一個看不懂的欄位
    newer = tmp_path / "newer.ktnproj"
    with zipfile.ZipFile(target) as src, zipfile.ZipFile(newer, "w", zipfile.ZIP_DEFLATED) as dst:
        for item in src.infolist():
            data = src.read(item.filename)
            if item.filename == "project.json":
                v = json.loads(data)
                v["format_version"] = 99
                v["lyric"]["meta"]["from_the_future"] = True
                data = json.dumps(v).encode()
            dst.writestr(item.filename, data)
    back = karastella.Session.open(str(newer), workdir=str(tmp_path))
    assert back.read_only == "newer" and back.row_count() == s.row_count()
    with pytest.raises(karastella.SaveFailed):
        back.save(str(tmp_path / "copy.ktnproj"), str(tmp_path))
    assert not (tmp_path / "copy.ktnproj").exists()
    diags = [json.loads(x) for x in back.diagnostics_json()]
    codes = {d["code"] for d in diags[0]}
    assert {"project.newer_version", "project.unknown_field"} <= codes


def _tone(path, seconds=0.3):
    """小聲的合成音（不是歌曲）。"""
    with wave.open(str(path), "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(8000)
        w.writeframes(b"".join(struct.pack("<h", (i % 40) * 20) for i in range(int(8000 * seconds))))


def _studio(qtbot, tmp_path):
    win = build_main_window()
    qtbot.addWidget(win)
    win.workdir = Workdir(tmp_path, "ok")
    return win


def _open(qtbot, win, path):
    win.document.open_path(path)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)


def test_audio_can_be_embedded_in_the_project(qtbot, tmp_path, language, monkeypatch):
    """另存專案勾「嵌入音訊」：音檔不見了照樣能播；不勾就只留位置（dialogs §3、project-format §3）。"""
    from karastella_qt import filedlg

    language("zh-Hant-TW")
    song, target = tmp_path / "tone.wav", tmp_path / "sample.kstproj"
    _tone(song)
    win = _studio(qtbot, tmp_path)
    _open(qtbot, win, SAMPLE)
    tr, asked = win.transport, []

    def answer(on):
        def save(parent, **k):
            asked.append(k["check"])
            return target, 0, on

        monkeypatch.setattr(filedlg, "file_save", save)

    # 還沒有音檔：對話框沒有這個核取方塊
    monkeypatch.setattr(filedlg, "file_save", lambda parent, **k: asked.append(k["check"]))
    assert not win.document.save_as()
    assert asked == [None]
    tr.load_path(song)
    qtbot.waitUntil(lambda: tr.data is not None, timeout=10_000)
    answer(True)
    assert win.document.save_as()
    assert asked[-1] == ("嵌入音訊（檔案約增加 0.1 MB）(&E)", False)
    with zipfile.ZipFile(target) as z:
        assert z.read("audio/tone.wav") == song.read_bytes()

    # 原來的音檔不見了：從專案檔播
    kept = song.read_bytes()
    song.unlink()
    again = _studio(qtbot, tmp_path)
    _open(qtbot, again, target)
    qtbot.waitUntil(lambda: again.transport.data is not None, timeout=10_000)
    assert again.document.session.audio()["embedded"] and not again.document.session.dirty
    # 直接儲存照樣帶著
    assert again.document.save()
    with zipfile.ZipFile(target) as z:
        assert z.read("audio/tone.wav") == kept

    # 另存時不勾：拿掉
    answer(False)
    assert again.document.save_as()
    assert asked[-1][1] is True
    with zipfile.ZipFile(target) as z:
        assert not [n for n in z.namelist() if n.startswith("audio/")]


def test_embedding_asks_when_the_audio_cannot_be_read(qtbot, tmp_path, language, monkeypatch):
    from karastella_qt import plain
    from PySide6.QtWidgets import QMessageBox

    language("zh-Hant-TW")
    song, target = tmp_path / "tone.wav", tmp_path / "sample.kstproj"
    _tone(song)
    win = _studio(qtbot, tmp_path)
    _open(qtbot, win, SAMPLE)
    win.transport.load_path(song)
    qtbot.waitUntil(lambda: win.transport.data is not None, timeout=10_000)
    win.document.session.embed_wanted = True
    _tone(song, 0.5)  # 同一個位置換成另一個音檔：不是綁定的那一個
    said = []
    monkeypatch.setattr(plain, "confirm", lambda *a, **k: said.append(a[2]))
    assert not win.document._save_to(target) and not target.exists()
    assert "tone.wav" in said[0]
    monkeypatch.setattr(plain, "confirm", lambda *a, **k: True)
    assert win.document._save_to(target)
    assert not win.document.session.embed_wanted


def test_recovery_takes_the_audio_from_the_project(tmp_path):
    """自動存檔不帶音檔：復原時從原專案檔拿回來（dialogs §3.2）。"""
    song, target = tmp_path / "tone.wav", tmp_path / "sample.kstproj"
    _tone(song)
    s = karastella.Session.open(str(SAMPLE))
    data = karastella.AudioLoad(str(song)).run()
    s.set_audio(str(song), data.sha256, data.duration_ms)
    s.embed_wanted = True
    assert s.embed_pending() is None
    s.save(str(target), str(tmp_path))
    song.unlink()
    auto = s.autosave_snapshot("a" * 32, "project", str(target)).write(str(tmp_path))
    with zipfile.ZipFile(auto) as z:
        assert not [n for n in z.namelist() if n.startswith("audio/")]
    # 自動存檔的內容沒有音檔，指回原專案檔之後就有
    back = karastella.Session.open(str(auto))
    assert back.embedded_load() is None and back.embed_wanted
    back.recovered(str(target), str(tmp_path))
    assert back.audio()["embedded"]
    assert back.embedded_load().run().sha256 == data.sha256
