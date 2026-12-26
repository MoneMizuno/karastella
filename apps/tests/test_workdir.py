"""工作目錄的選擇與變更（design/dialogs §3）：資料夾都在 pytest 的 basetemp（工作區的 target/）裡。"""

import sys
from pathlib import Path

import karastella
import pytest
from karastella_qt import workdir
from karastella_qt.i18n import translate
from karastella_qt.settings import Settings
from PySide6.QtWidgets import QWidget


def scripted(*answers):
    """依序回傳的假 pick。"""
    seq = list(answers)

    def pick(_start):
        return seq.pop(0) if seq else None

    return pick


def test_unset_then_chosen(tmp_path):
    s = Settings(tmp_path / "config")
    assert workdir.current(s).status == "unset"
    target = tmp_path / "songs"
    target.mkdir()
    got = workdir.choose(None, s, pick=scripted(target), confirm=lambda p: False, warn=lambda t: None)
    assert got == target
    wd = workdir.current(s)
    assert wd.usable and wd.path == target
    # 檢查沒有在資料夾裡留下東西
    assert list(target.iterdir()) == []


def test_denied_places_are_refused_with_a_reason(tmp_path):
    s = Settings(tmp_path / "config")
    warnings = []
    inside_config = tmp_path / "config" / "sub"
    inside_config.mkdir(parents=True)
    got = workdir.choose(None, s, pick=scripted(inside_config, tmp_path / "missing"), confirm=lambda p: True, warn=warnings.append)
    assert got is None
    assert warnings == [workdir.reason_text("settings_folder"), workdir.reason_text("missing")]
    assert workdir.current(s).status == "unset"


def test_a_drive_root_holding_the_settings_folder_is_refused_before_any_confirmation(tmp_path):
    s = Settings(tmp_path / "config")
    root = Path(tmp_path.anchor)
    asked, warnings = [], []
    got = workdir.choose(None, s, pick=scripted(root), confirm=lambda p: asked.append(p) or False, warn=warnings.append)
    assert got is None and asked == []
    assert warnings == [workdir.reason_text("settings_folder")]


def test_the_home_folder_needs_confirmation_and_declining_writes_nothing(tmp_path):
    s = Settings(tmp_path / "config")
    home = Path.home()
    if tmp_path.is_relative_to(home):
        pytest.skip("工作區在家目錄底下：家目錄包含設定資料夾，會先被擋下")
    asked = []
    got = workdir.choose(None, s, pick=scripted(home), confirm=lambda p: asked.append(p) or False, warn=lambda t: None)
    # 確認之前只做判斷、不寫檔；拒絕就不用
    assert got is None and asked == [home]
    assert workdir.current(s).status == "unset"


def test_a_missing_workdir_is_reported(tmp_path):
    s = Settings(tmp_path / "config")
    gone = tmp_path / "gone"
    gone.mkdir()
    assert workdir.choose(None, s, pick=scripted(gone), confirm=lambda p: True, warn=lambda t: None) == gone
    gone.rmdir()
    wd = workdir.current(s)
    assert wd.path == gone and wd.status == "missing" and not wd.usable


@pytest.mark.skipif(sys.platform != "win32", reason="Windows 的資料夾對話框")
def test_the_real_folder_dialog_picks_the_shown_folder(qtbot, tmp_path):
    s = Settings(tmp_path / "config")
    target = tmp_path / "picked"
    target.mkdir()
    parent = QWidget()
    qtbot.addWidget(parent)
    parent.show()
    qtbot.waitExposed(parent)
    probe = karastella.DialogDismisser(int(parent.winId()), "ok", linger_ms=200, timeout_ms=10_000)
    got = workdir.choose(parent, s, start=target, confirm=lambda p: False, warn=lambda t: None)
    seen = probe.join()
    assert seen["found"] and seen["owner_disabled"]
    assert seen["title"] == translate("Workdir", "選擇工作目錄")
    assert got == target and workdir.current(s).usable


def test_first_run_later_leaves_it_unset(qtbot, tmp_path):
    from PySide6.QtCore import QTimer
    from PySide6.QtWidgets import QApplication, QMessageBox

    s = Settings(tmp_path / "config")
    seen = {}

    def press_later():
        box = QApplication.activeModalWidget()
        if not isinstance(box, QMessageBox):
            QTimer.singleShot(50, press_later)
            return
        # macOS 的訊息方塊不顯示標題（系統的規範；Qt 回空字串）
        seen["title"] = box.windowTitle() if sys.platform != "darwin" else translate("Workdir", "選擇工作目錄")
        seen["buttons"] = [b.text() for b in box.buttons()]
        later = [b for b in box.buttons() if box.buttonRole(b) == QMessageBox.ButtonRole.RejectRole][0]
        later.click()

    QTimer.singleShot(50, press_later)
    assert workdir.first_run(None, s) is None
    assert seen["title"] == translate("Workdir", "選擇工作目錄")
    assert len(seen["buttons"]) == 2
    assert workdir.current(s).status == "unset"
