"""把每個指令開得出來的對話框都打開一次（gui-style §7、design/dialogs §1）：
- 縮得進小螢幕：1080p、放大 150% 時可用的高度約 640（扣掉工作列與標題列），再高「確定」就在畫面外；
- 標籤不露出「&」：帶助記符的標籤要有搭配的欄位；
- 清單沒有資料時中間有灰字（emptyhint），不是只剩表頭；
- 同一頁的助記符不重複（重複時 Alt＋字母只移焦點、不會按下去）；
- 每個欄位都有報讀軟體念得出來的名稱。
"""

import re

import pytest
from karastella_qt import plain
from karastella_qt.emptyhint import EmptyHint
from karastella_qt.workdir import Workdir
from karastella_studio.app import build_main_window
from PySide6.QtCore import Qt
from PySide6.QtGui import QDesktopServices
from PySide6.QtWidgets import (
    QAbstractButton,
    QAbstractItemView,
    QApplication,
    QComboBox,
    QDialog,
    QGroupBox,
    QHeaderView,
    QInputDialog,
    QLabel,
    QListWidget,
    QMenu,
    QMessageBox,
    QScrollArea,
    QStackedWidget,
)

SMALL = (1200, 640)
# 頁的清單：固定的幾頁，不會空
PAGES = {"options.pages", "lyricsSettings.pages"}
# 開系統的對話框、離開程式，或啟動別的程式
SKIP = {"file.quit", "file.exit", "file.close", "help.aboutQt", "tools.launchLyrics", "help.openLog"}
SAMPLE = "[ti:t]\n[00:01.00]<00:01.00>か<00:01.50>き<00:02.00>\n[00:03.00]く\nけこ\n"


def in_combo(view):
    """下拉選單彈出來的那個清單。"""
    w = view.parentWidget()
    while w is not None and not isinstance(w, QDialog):
        if isinstance(w, QComboBox):
            return True
        w = w.parentWidget()
    return False


def problems(dlg):
    """這個對話框的問題（空的＝沒有）。"""
    out = []
    size = dlg.minimumSizeHint().expandedTo(dlg.minimumSize())
    if size.width() > SMALL[0] or size.height() > SMALL[1]:
        out.append(f"最小也要 {size.width()}×{size.height()}，小螢幕放不下")
    for lab in dlg.findChildren(QLabel):
        if lab.buddy() is None and lab.textFormat() != Qt.TextFormat.RichText and re.search(r"&(?!&)\w", lab.text().replace("&&", "")):
            out.append(f"標籤露出 &：{lab.text()!r}")
    for view in dlg.findChildren(QAbstractItemView):
        if isinstance(view, QHeaderView) or in_combo(view):
            continue
        if view.objectName() not in PAGES and view.viewport().findChild(EmptyHint) is None:
            out.append(f"清單沒有空狀態：{view.objectName() or type(view).__name__}")
    return out


@pytest.fixture
def opened(monkeypatch):
    """記下每個開出來的對話框與它的問題；開了就關、當作按取消。"""
    seen = {}

    def run(self, *_a):
        self.setAttribute(Qt.WidgetAttribute.WA_DontShowOnScreen)
        self.show()
        bad = [] if isinstance(self, QMessageBox) else problems(self)
        seen.setdefault(type(self).__name__, set()).update(bad)
        self.hide()
        return 0

    monkeypatch.setattr(QDialog, "exec", run)
    monkeypatch.setattr(QMessageBox, "exec", run)
    # 要你確認的一律答「否」、告知的看過就好
    for name in ("confirm", "question", "warning", "information"):
        monkeypatch.setattr(plain, name, lambda *_a, **_k: False)
    monkeypatch.setattr(QMenu, "exec", lambda *_a, **_k: None)
    monkeypatch.setattr(QDesktopServices, "openUrl", staticmethod(lambda *_a: True))
    for name, value in (("getDouble", (1.0, False)), ("getInt", (1, False)), ("getText", ("", False)), ("getItem", ("", False))):
        monkeypatch.setattr(QInputDialog, name, staticmethod(lambda *_a, _v=value, **_k: _v))
    seen_dialogs = lambda: [w for w in QApplication.topLevelWidgets() if isinstance(w, QDialog) and w.isVisible()]
    # 不擋住主視窗的對話框（尋找、批次）：指令跑完還開著的也看
    return seen, lambda: [run(w) for w in seen_dialogs()]


def open_everything(qtbot, tmp_path, monkeypatch, look):
    """開一份歌詞，每個開得出對話框的指令都按一次；每次之後叫 `look`（不擋住主視窗的對話框還開著）。"""
    import karastella
    from karastella_qt.settings import Settings

    for name in ("file_open", "file_save", "folder_pick"):
        monkeypatch.setattr(karastella, name, lambda *_a, **_k: None, raising=False)
    win = build_main_window(settings=Settings(tmp_path / "config"))
    qtbot.addWidget(win)
    win.workdir = Workdir(tmp_path, "ok")
    win.show()
    p = tmp_path / "song.lrc"
    p.write_text(SAMPLE, encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    row = win.document.session.rows(0, 1)[0]
    win.editing.on_click(row[1], row[2], 0)
    for cid in win.commands.ids():
        action = win.commands.action(cid)
        if cid in SKIP or action.isCheckable() or not action.isEnabled():
            continue
        action.trigger()
        look()


def letters_twice(dlg):
    """每一頁現在看得到的助記符：（收集到幾個, [重複的那幾組文字]）。"""
    most, twice = 0, []
    pages = [(st, i) for st in dlg.findChildren(QStackedWidget) for i in range(st.count())] or [(None, 0)]
    for st, i in pages:
        if st is not None:
            st.setCurrentIndex(i)
        QApplication.processEvents()
        texts = [(w, w.text()) for w in dlg.findChildren(QLabel) if w.buddy() is not None]
        texts += [(w, w.text()) for w in dlg.findChildren(QAbstractButton)]
        texts += [(w, w.title()) for w in dlg.findChildren(QGroupBox)]
        found = {}
        for w, text in texts:
            m = re.search(r"&(\w)", text.replace("&&", ""))
            if m and w.isVisible():
                found.setdefault(m.group(1).upper(), []).append(text)
        most = max(most, len(found))
        twice += [t for t in found.values() if len(t) > 1]
    return most, twice


@pytest.mark.parametrize("lang", ["zh-Hant-TW", "en", "ja", "ko"])
def test_letters_are_unique_on_every_page(qtbot, tmp_path, language, monkeypatch, opened, lang):
    """每個對話框的每一頁（匯出是每一種格式）：四種語言的助記符都不重複。桌面歌詞設定在 test_lyrics_context_coverage.py。"""
    counts, bad = {}, {}

    def run(self, *_a):
        self.setAttribute(Qt.WidgetAttribute.WA_DontShowOnScreen)
        self.show()
        box = getattr(self, "format_box", None)
        for i in range(box.count() if box is not None else 1):
            if box is not None:
                box.setCurrentIndex(i)
            most, twice = letters_twice(self)
            name = type(self).__name__
            counts[name] = max(counts.get(name, 0), most)
            if twice:
                bad[name] = twice
        self.hide()
        return 0

    monkeypatch.setattr(QDialog, "exec", run)
    monkeypatch.setattr(QMessageBox, "exec", run)
    language(lang)
    open_everything(qtbot, tmp_path, monkeypatch, lambda: [run(w) for w in QApplication.topLevelWidgets() if isinstance(w, QDialog) and w.isVisible()])
    assert bad == {}
    # 真的看到了字母（標籤的寫法改掉時，這個測試不會變成什麼都沒看）
    assert counts["ExportDialog"] > 20 and counts["OptionsDialog"] > 15 and len(counts) > 20


@pytest.mark.parametrize("lang", ["zh-Hant-TW", "en"])
def test_every_field_has_a_name_for_screen_readers(qtbot, tmp_path, language, monkeypatch, opened, lang):
    """主視窗、每個對話框、桌面歌詞設定的每個欄位：報讀軟體念得出名稱（標籤、自己設的，或 fieldnames 補上的）。"""
    from karastella_lyrics.app import Lyrics
    from karastella_qt import fieldnames
    from karastella_qt.settings import Settings

    seen, bad = set(), {}

    def look(win):
        name = win.objectName() or type(win).__name__
        seen.add(name)
        if left := [f"{type(w).__name__} {w.objectName()}" for w in fieldnames.name_fields(win)]:
            bad[name] = left

    def run(self, *_a):
        self.setAttribute(Qt.WidgetAttribute.WA_DontShowOnScreen)
        self.show()
        look(self)
        self.hide()
        return 0

    monkeypatch.setattr(QDialog, "exec", run)
    monkeypatch.setattr(QMessageBox, "exec", run)
    language(lang)
    open_everything(qtbot, tmp_path, monkeypatch, lambda: [run(w) if isinstance(w, QDialog) else look(w) for w in QApplication.topLevelWidgets() if w.isVisible()])
    cfg = tmp_path / "lyrics-config"
    lyr = Lyrics(Settings(cfg), None, None, cfg, workdir=None, tray=False)
    for win in (lyr.open_settings(), lyr.show_panel(), lyr.show_welcome()):
        run(win)
    lyr.close()
    assert bad == {}
    assert {"dialog.export", "dialog.options", "dialog.lyricsSettings"} <= seen


def test_names_come_from_the_label_beside_the_field(qtbot):
    """同一列前面的標籤、選項按鈕；整句的說明與數字不算；自己設的名稱、帶搭配標籤的不動；下面另外的視窗不碰。"""
    from karastella_qt import fieldnames
    from PySide6.QtWidgets import QFormLayout, QHBoxLayout, QRadioButton, QSpinBox, QToolButton, QVBoxLayout, QWidget

    win = QWidget()
    win.setWindowTitle("標題")
    qtbot.addWidget(win)
    col = QVBoxLayout(win)
    form = QFormLayout()
    boxes = {}

    def spin(key):
        boxes[key] = QSpinBox()
        return boxes[key]

    form.addRow("字級(&S)：", spin("buddy"))
    form.addRow(QLabel("字距："), spin("form"))
    col.addLayout(form)
    row = QHBoxLayout()
    for w in (QRadioButton("行號(&L)"), spin("radio"), QLabel("00:01.00"), spin("number")):
        row.addWidget(w)
    col.addLayout(row)
    col.addWidget(QLabel("請先選擇一個檔案。沒有選擇時不會套用。"))
    col.addWidget(spin("sentence"))
    own = spin("own")
    own.setAccessibleName("自己設的")
    col.addWidget(own)
    icon = QToolButton()
    icon.setToolTip("放大（Ctrl＋滾輪）\n第二行")
    col.addWidget(icon)
    child = QDialog(win)
    inner = QSpinBox(child)
    assert fieldnames.name_fields(win) == []
    names = {k: w.accessibleName() for k, w in boxes.items()}
    assert names == {"buddy": "", "form": "字距", "radio": "行號", "number": "標題", "sentence": "標題", "own": "自己設的"}
    assert icon.accessibleName() == "放大（Ctrl＋滾輪）"
    assert inner.accessibleName() == ""


def test_every_dialog_fits_a_small_screen_and_shows_its_empty_state(qtbot, tmp_path, language, monkeypatch, opened):
    seen, look = opened
    language("zh-Hant-TW")
    open_everything(qtbot, tmp_path, monkeypatch, look)
    bad = {name: sorted(what) for name, what in seen.items() if what}
    assert bad == {}
    # 真的開到了主要的那些（指令改名或擋下時，這個測試不會變成什麼都沒看）
    assert {"OptionsDialog", "ExportDialog", "MetaDialog", "PluginsDialog", "ShortcutsDialog", "BatchDialog", "SingersDialog", "TransformDialog", "FindDialog"} <= set(seen)


@pytest.mark.parametrize("lang", ["zh-Hant-TW", "en", "ja", "ko"])
def test_no_page_needs_sideways_scrolling(qtbot, tmp_path, language, monkeypatch, lang):
    """選項、桌面歌詞設定、匯出（每一種格式）：預設大小就看得到每個欄位的右邊，不出現左右的捲動列。"""
    from pathlib import Path

    from karastella_lyrics.app import Lyrics
    from karastella_qt import winpos
    from karastella_qt.settings import Settings

    # 離屏的螢幕只有 800 寬：照實際的螢幕，不縮
    monkeypatch.setattr(winpos, "fit", lambda _w: None)
    bad = {}

    def look(dlg):
        for st in [None, *dlg.findChildren(QStackedWidget)]:
            for i in range(st.count() if st is not None else 1):
                if st is not None:
                    st.setCurrentIndex(i)
                QApplication.processEvents()
                for area in dlg.findChildren(QScrollArea):
                    if area.isVisible() and area.widget() is not None and area.widget().minimumSizeHint().width() > area.viewport().width():
                        bad[area.objectName()] = (area.widget().minimumSizeHint().width(), area.viewport().width())

    def run(self, *_a):
        self.setAttribute(Qt.WidgetAttribute.WA_DontShowOnScreen)
        self.show()
        look(self)
        box = getattr(self, "format_box", None)
        for i in range(box.count() if box is not None else 0):
            box.setCurrentIndex(i)
            look(self)
        seen.append(type(self).__name__)
        self.hide()
        return 0

    seen = []
    monkeypatch.setattr(QDialog, "exec", run)
    language(lang)
    win = build_main_window(settings=Settings(tmp_path / "config"))
    qtbot.addWidget(win)
    win.show()
    p = tmp_path / "song.lrc"
    p.write_text(SAMPLE, encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    # 測試資料夾的路徑很長，會把「工作目錄」那一格撐寬、遮住別頁的問題
    win.workdir = Workdir(Path("D:/Lyrics"), "ok")
    win.commands.action("tools.options").trigger()
    win.commands.action("file.export").trigger()
    cfg = tmp_path / "lyrics-config"
    lyr = Lyrics(Settings(cfg), None, None, cfg, workdir=None, tray=False)
    dlg = lyr.open_settings()
    run(dlg)
    dlg.close()
    assert {"OptionsDialog", "ExportDialog", "SettingsDialog"} <= set(seen)
    assert bad == {}


def test_the_hint_comes_and_goes_with_the_rows(qtbot):
    from karastella_qt.emptyhint import hinted

    box = hinted(QListWidget(), "沒有東西")
    qtbot.addWidget(box)
    box.resize(300, 200)
    box.show()
    hint = box.empty_hint
    assert hint.isVisible() and hint.text() == "沒有東西"
    box.addItem("a")
    assert not hint.isVisible()
    box.clear()
    assert hint.isVisible()
    # 跟著清單的大小；滑鼠穿過去（右鍵選單照舊由清單收）
    box.resize(500, 300)
    assert box.viewport().rect().contains(hint.geometry()) and hint.width() > 400
    assert hint.testAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents)
