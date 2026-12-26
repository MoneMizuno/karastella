"""檔案對話框的唯一入口（karastella_qt.filedlg）：平台薄層（Windows）→ Qt 的對話框（Linux）→ 暫時輸入路徑（macOS，PV-124）。
macOS 上原本一選工作目錄就丟 NotImplementedError（其他畫面測試都把選檔換成假的，沒測到）。
⚠ Windows 上不建 QFileDialog：它關閉時寫 Qt 的共用設定，Windows 是登錄檔、改不了位置（實測寫進了
HKCU\\Software\\QtProject，已清掉）。Qt 對話框的測試只在 Linux 跑（那裡已改到設定資料夾）。
"""

import sys
from pathlib import Path

import karastella
import pytest
from karastella_qt import filedlg, plain, settings
from karastella_qt.settings import Settings
from PySide6.QtWidgets import QMessageBox, QWidget

LINUX = sys.platform.startswith("linux")


def _unsupported(*_a, **_k):
    raise NotImplementedError("這個平台沒有檔案對話框的薄層")


@pytest.fixture
def no_shell(monkeypatch):
    for name in ("file_open", "file_save", "folder_pick"):
        monkeypatch.setattr(karastella, name, _unsupported)


@pytest.fixture
def typed(monkeypatch):
    """走「暫時輸入路徑」那一條（macOS 的情況），輸入框換成依序回答。"""
    monkeypatch.setattr(filedlg, "_use_qt_dialog", lambda: False)
    answers = []
    asked = []

    def ask(parent, title, label, text):
        asked.append((title, label, text))
        return answers.pop(0) if answers else ("", False)

    monkeypatch.setattr(filedlg, "_ask_text", ask)
    return answers, asked


def test_shell_layer_is_used_when_present(qtbot, monkeypatch):
    calls = []
    monkeypatch.setattr(karastella, "folder_pick", lambda owner, **k: calls.append((owner, k)) or "C:/x")
    monkeypatch.setattr(filedlg, "_ask_text", lambda *a: pytest.fail("不該問路徑"))
    w = QWidget()
    qtbot.addWidget(w)
    assert filedlg.folder_pick(w, title="t", folder=Path("C:/y")) == "C:/x"
    assert calls[0][0] == int(w.winId())
    assert calls[0][1]["folder"] == str(Path("C:/y"))


def test_qt_settings_redirect_only_where_it_works(tmp_path):
    s = Settings(tmp_path / "config")
    if LINUX:
        assert settings.qt_settings_dir() == s.path / "qt"
    else:
        # Windows（登錄檔）、macOS（偏好設定）改不了位置：不用 Qt 的檔案對話框
        assert settings.redirect_qt_settings(s.path) is None


def test_typed_folder(qtbot, tmp_path, no_shell, typed):
    """Mac 上原本丟例外的那一條：選工作目錄。"""
    from karastella_qt import workdir

    answers, asked = typed
    s = Settings(tmp_path / "config")
    songs = tmp_path / "songs"
    songs.mkdir()
    answers.append((str(songs), True))
    w = QWidget()
    qtbot.addWidget(w)
    got = workdir.choose(w, s, confirm=lambda p: False, warn=lambda t: None)
    assert got == songs
    assert workdir.current(s).usable
    assert len(asked) == 1


def test_typed_missing_path_asks_again(qtbot, tmp_path, monkeypatch, no_shell, typed):
    answers, asked = typed
    monkeypatch.setattr(plain, "warning", lambda *a, **k: QMessageBox.StandardButton.Ok)
    good = tmp_path / "a.lrc"
    good.write_text("x", encoding="utf-8")
    answers += [(str(tmp_path / "nope.lrc"), True), (f'"{good}"', True)]
    w = QWidget()
    qtbot.addWidget(w)
    assert filedlg.file_open(w, title="開啟", folder=tmp_path) == [good]
    assert len(asked) == 2
    # 第二次預設是上次打的
    assert asked[1][2] == str(tmp_path / "nope.lrc")


def test_typed_cancel(qtbot, no_shell, typed):
    w = QWidget()
    qtbot.addWidget(w)
    assert filedlg.folder_pick(w) is None
    assert filedlg.file_open(w) is None
    assert filedlg.file_save(w) is None


def test_typed_save_adds_extension_and_picks_filter(qtbot, tmp_path, no_shell, typed):
    answers, asked = typed
    answers.append((str(tmp_path / "out"), True))
    answers.append((str(tmp_path / "x.srt"), True))
    w = QWidget()
    qtbot.addWidget(w)
    filters = [("LRC", ["*.lrc"]), ("SRT", ["*.srt"])]
    assert filedlg.file_save(w, folder=tmp_path, file_name="song.lrc", filters=filters, default_extension="lrc") == (tmp_path / "out.lrc", 0)
    assert asked[0][2] == str(tmp_path / "song.lrc")
    assert filedlg.file_save(w, folder=tmp_path, filters=filters) == (tmp_path / "x.srt", 1)
    # 對話框只回路徑，不寫檔
    assert not (tmp_path / "out.lrc").exists()


def test_typed_save_confirms_overwrite(qtbot, tmp_path, monkeypatch, no_shell, typed):
    answers, _ = typed
    existing = tmp_path / "a.lrc"
    existing.write_text("x", encoding="utf-8")
    monkeypatch.setattr(plain, "question", lambda *a, **k: QMessageBox.StandardButton.No)
    answers.append((str(existing), True))
    w = QWidget()
    qtbot.addWidget(w)
    assert filedlg.file_save(w) is None


# ── Linux：Qt 的對話框（顯示的那一步換成直接填答案；最後一項真的開再關）


@pytest.mark.skipif(not LINUX, reason="Qt 的檔案對話框只在 Linux 用（別的平台會寫到設定資料夾以外）")
def test_linux_qt_dialogs(qtbot, tmp_path, monkeypatch, no_shell):
    from PySide6.QtWidgets import QDialog, QFileDialog

    Settings(tmp_path / "config")
    song = tmp_path / "a.lrc"
    song.write_text("[00:01.00]x\n", encoding="utf-8")
    songs = tmp_path / "songs"
    songs.mkdir()
    seen = {}

    def answer(fill):
        def fake(dlg):
            seen["dlg"] = dlg
            dlg.setOption(QFileDialog.Option.DontUseNativeDialog, True)
            fill(dlg)
            return QDialog.DialogCode.Accepted

        monkeypatch.setattr(filedlg, "_exec", fake)

    w = QWidget()
    qtbot.addWidget(w)
    answer(lambda d: d.selectFile(str(song)))
    assert filedlg.file_open(w, folder=tmp_path, filters=[("歌詞", ["*.lrc"]), ("全部", ["*"])], filter_index=1) == [song]
    assert seen["dlg"].nameFilters() == ["歌詞 (*.lrc)", "全部 (*)"]
    answer(lambda d: (d.selectNameFilter("SRT (*.srt)"), d.selectFile(str(tmp_path / "out.srt"))))
    assert filedlg.file_save(w, folder=tmp_path, filters=[("LRC", ["*.lrc"]), ("SRT", ["*.srt"])], default_extension="lrc") == (tmp_path / "out.srt", 1)
    answer(lambda d: d.selectFile(str(songs)))
    assert filedlg.folder_pick(w, ok_label="選擇這個資料夾", folder=tmp_path) == songs
    assert seen["dlg"].fileMode() == QFileDialog.FileMode.Directory


@pytest.mark.skipif(not LINUX, reason="Qt 的檔案對話框只在 Linux 用")
def test_linux_real_qt_dialog_writes_only_into_config(qtbot, tmp_path):
    """真的開 Qt 的對話框、1 秒後取消；不丟例外，Qt 的紀錄寫在設定資料夾的 qt/。"""
    from PySide6.QtCore import QTimer
    from PySide6.QtWidgets import QApplication, QFileDialog

    s = Settings(tmp_path / "config")
    w = QWidget()
    qtbot.addWidget(w)
    w.show()

    def close():
        for x in QApplication.topLevelWidgets():
            if isinstance(x, QFileDialog):
                x.reject()

    QTimer.singleShot(1000, close)
    assert filedlg.folder_pick(w, title="選擇工作目錄", folder=tmp_path) is None
    QApplication.processEvents()
    assert [p for p in (s.path / "qt").rglob("*") if p.is_file()]
