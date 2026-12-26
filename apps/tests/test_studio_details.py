"""幾個小地方：選項頁寫出目前的狀態、載不進來的音檔寫原因、翻譯面板的 Del、屬性的預設聲部、桌面歌詞設定的零星項目。"""

import pytest
from karastella_qt.settings import Settings
from karastella_studio import options
from karastella_studio.app import build_main_window
from PySide6.QtCore import QEvent, Qt
from PySide6.QtGui import QKeyEvent
from PySide6.QtWidgets import QApplication, QLabel, QPushButton

LYRICS = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n[00:03.00]<00:03.00>う<00:03.50>え<00:04.00>\n"


@pytest.fixture
def win(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    w = build_main_window(settings=Settings(tmp_path / "config"))
    qtbot.addWidget(w)
    w.resize(1300, 800)
    w.show()
    lrc = tmp_path / "song.lrc"
    lrc.write_text(LYRICS, encoding="utf-8")
    w.document.open_path(lrc)
    qtbot.waitUntil(lambda: not w.document.busy, timeout=10_000)
    return w


def test_options_show_the_current_order_and_info_state(qtbot, win):
    """歌詞探索的順序寫成畫面上的名稱（不是設定檔的鍵）；曲目資訊頁寫出辨識資訊區塊是開是關，跟著「慣例」頁變。"""
    d = options.OptionsDialog(win.options)
    qtbot.addWidget(d)
    order = d.findChild(QLabel, "options.discoveryOrder").text()
    assert "工作目錄 → 音檔旁（同名） → 歌詞資料夾 → 內嵌歌詞" in order and "sidecar" not in order
    state = d.findChild(QLabel, "options.infoState")
    assert "開" in state.text()
    d.widgets["conventions.recognize_info"].setChecked(False)
    assert "關（" in state.text()


def test_failed_audio_says_why(qtbot, win, tmp_path, monkeypatch):
    """載不進來的音檔：時間軸與狀態列都寫哪一個檔、為什麼（訊息框另外跳，這裡不等它）。"""
    from karastella_studio import transport

    monkeypatch.setattr(transport.QMessageBox, "exec", lambda _box: 0)
    bad = tmp_path / "壞掉.mp3"
    bad.write_bytes(b"\x00" * 4096)
    win.transport.load_path(bad)
    qtbot.waitUntil(lambda: win.transport.state == "failed", timeout=10_000)
    text = win.timeline.empty_text()
    assert "壞掉.mp3" in text and "（" in text
    assert "音訊載入失敗" in win.statusBar().currentMessage()


def test_delete_key_in_the_translation_panel(qtbot, win):
    """翻譯面板的軌清單按 Del＝刪除目前軌（走同一個指令，先確認）。"""
    s = win.document.session
    _tid, cs = s.add_track("translation", name="中文")
    win.editing._apply(cs)
    fired = []
    act = win.commands.action("lyric.track.delete")
    act.triggered.disconnect()
    act.triggered.connect(lambda: fired.append(True))
    act.setEnabled(True)
    box = win.translation_panel.track_box
    QApplication.sendEvent(box, QKeyEvent(QEvent.Type.KeyPress, Qt.Key.Key_Delete, Qt.KeyboardModifier.NoModifier))
    assert fired == [True]


def test_the_track_default_part_is_labelled(qtbot, win):
    """自己沒標聲部、軌有預設時寫「（軌的預設）」，和自己標的分開。"""
    s = win.document.session
    tid, cs = s.add_track("simultaneous", name="合唱", part="backing")
    win.editing._apply(cs)
    main = next(r for r in s.rows(0, s.row_count()) if r[0] == "main")
    s.add_pair_line(tid, main[2], "か")
    win.document.table.model_.reset_rows()
    line = next(r for r in s.rows(0, s.row_count()) if r[1] == tid)
    win.editing.on_click(line[1], line[2], "head")
    note = win.properties.part_note.text()
    assert "（軌的預設）" in note and "伴唱" in note
    win.commands.action("lyric.mark.part.lead").trigger()
    assert win.properties.part_note.text() == ""


def test_every_reminder_has_a_name(qtbot, win):
    """設定檔裡的提醒在「提醒」頁都寫名稱，不是設定檔的鍵。"""
    from PySide6.QtWidgets import QFormLayout

    settings = win.options.settings
    assert settings.save({"reminders.stall_autofill_intro": "never", "reminders.stall_autofill": "never"}).ok
    d = options.OptionsDialog(win.options)
    qtbot.addWidget(d)
    names = []
    for key in ("reminders.stall_autofill_intro", "reminders.stall_autofill", "reminders.auto_reading"):
        w = d.widgets[key]
        form = w.parentWidget().layout()
        while not isinstance(form, QFormLayout):
            w = w.parentWidget()
            form = w.parentWidget().layout()
        names.append(form.labelForField(w).text())
    assert not any("_" in x for x in names) and len(set(names)) == 3, names


def test_saving_over_a_link_says_so(qtbot, win, tmp_path):
    """存檔的位置原本是連結：換成一般檔案，連結指到的檔不動，狀態列說明一次。"""
    from karastella_qt.workdir import Workdir

    work = tmp_path / "work"
    work.mkdir()
    target = work / "real.kstproj"
    target.write_bytes(b"keep")
    link = work / "link.kstproj"
    try:
        link.symlink_to(target)
    except OSError:
        pytest.skip("這台電腦不能建符號連結")
    win.workdir = Workdir(work, "ok")
    assert win.document._save_to(link)
    assert "原本是連結" in win.statusBar().currentMessage()
    assert target.read_bytes() == b"keep" and not link.is_symlink()
    assert win.document._save_to(link)
    assert "原本是連結" not in win.statusBar().currentMessage()


@pytest.fixture
def dlg(qtbot, qapp, language, tmp_path):
    from karastella_lyrics.app import Lyrics

    language("zh-Hant-TW")
    lyr = Lyrics(Settings(tmp_path / "config"), None, None, tmp_path / "config", workdir=None, tray=False)
    lyr.explain_panel_close = False
    d = lyr.open_settings()
    qtbot.addWidget(d)
    yield d
    if d.isVisible():
        d.reject()
    lyr.close()


def test_small_things_in_the_lyrics_settings(qtbot, dlg):
    # 背景不透明度只在視窗樣式時可調
    mode, op = dlg.widgets["overlay.mode"], dlg.widgets["overlay.opacity"]
    assert mode.currentData() == "ktv" and not op.isEnabled()
    mode.setCurrentIndex(mode.findData("window"))
    assert op.isEnabled()
    # 找歌詞的順序可以拖曳
    from PySide6.QtWidgets import QAbstractItemView

    layers = dlg.layers
    assert layers.dragDropMode() == QAbstractItemView.DragDropMode.InternalMove
    first = layers.item(0).data(Qt.ItemDataRole.UserRole)
    assert layers.model().moveRow(layers.rootIndex(), 0, layers.rootIndex(), 2)
    assert dlg.value("discovery.order")[1] == first
    # 一般頁：開啟記錄檔位置
    assert dlg.findChild(QPushButton, "lyricsSettings.openLogs") is not None
