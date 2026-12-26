"""三語的截字與助記符（dialogs §12 的「三語版面不截字」「助記符不重複」）。

真的開視窗：主視窗（開了合成樣本與靜音音檔之後）與對話框（匯出、延遲校正、崩潰後復原、
平移、縮放、全曲偏移、尋找／取代、移至、分割單位、帶選項的影響預覽、文字面板），
三種語言各一次。
- 截字：看得到的標籤、按鈕、核取方塊、表頭的文字要放得下（自動換行的標籤與 Qt 的訊息框不算，它們自己排版）。
- 助記符：同一個對話框裡的按鈕、有搭配欄位的標籤，字母不重複（選單層級的由 tools/check_i18n.py 檢查）。
"""

import re
import sys

import karastella
import pytest
from karastella_qt.workdir import Workdir
from karastella_studio.app import build_main_window
from PySide6.QtWidgets import QAbstractButton, QCheckBox, QHeaderView, QLabel, QPushButton, QRadioButton, QToolButton, QWidget
from test_transport import make_wav, needs_output

LANGS = ["zh-Hant-TW", "ja", "en"]
MNEMONIC = re.compile(r"&(?!&)(.)")
SAMPLE_LRC = "[00:01.00]<00:01.00>a<00:01.50>b\n[00:03.00]<00:03.00>c\n"


def plain(text):
    """畫面上真的畫出來的字（拿掉助記符的 &）。macOS 不顯示助記符：中日文的「(&K)」整段拿掉（Qt 的做法），
    其他的只拿掉 &（macOS 實測：照畫出來的字算，差的剛好是「(K)」的寬）。"""
    if sys.platform == "darwin":
        text = re.sub(r"\(&[^&]\)", "", text)
    return re.sub(r"&(.)", r"\1", text)


def clipped(root):
    """放不下的文字：[(物件名或類別, 文字, 需要的寬, 實際的寬)]。"""
    out = []
    for w in [root, *root.findChildren(QWidget)]:
        if not w.isVisible() or w.width() <= 0:
            continue
        name = w.objectName() or type(w).__name__
        if isinstance(w, QLabel):
            if w.wordWrap() or not w.text() or w.pixmap() is not None and not w.pixmap().isNull():
                continue
            fm = w.fontMetrics()
            need = max(fm.horizontalAdvance(line) for line in plain(w.text()).splitlines() or [""])
            have = w.contentsRect().width() - 2 * w.margin() - (w.indent() if w.indent() > 0 else 0)
            if need > have + 1:
                out.append((name, w.text(), need, have))
        elif isinstance(w, (QPushButton, QCheckBox, QRadioButton)) or (isinstance(w, QToolButton) and w.text() and w.toolButtonStyle() != w.toolButtonStyle().ToolButtonIconOnly):
            if w.text() and w.width() + 1 < w.sizeHint().width():
                out.append((name, w.text(), w.sizeHint().width(), w.width()))
        elif isinstance(w, QHeaderView):
            model = w.model()
            if model is None:
                continue
            fm = w.fontMetrics()
            for i in range(w.count()):
                if w.isSectionHidden(i) or w.sectionResizeMode(i) == QHeaderView.ResizeMode.Stretch:
                    continue
                text = model.headerData(i, w.orientation())
                # 需要的寬照這個平台的樣式算（欄標題自己的 sizeHint 含樣式的邊距）；寫死「文字＋8」是照 Windows 的樣式估的，
                # Linux 的 Fusion 邊距比較小，Qt 照內容調好的欄寬其實放得下（Linux 測試環境）
                need = max(w.sectionSizeHint(i), fm.horizontalAdvance(text) + 2) if isinstance(text, str) else 0
                if isinstance(text, str) and text and need > w.sectionSize(i):
                    out.append((f"{name}[{i}]", text, need, w.sectionSize(i)))
    return out


def mnemonic_clashes(root):
    seen = {}
    for w in root.findChildren(QWidget):
        if not w.isVisible():
            continue
        text = w.text() if isinstance(w, QAbstractButton) else (w.text() if isinstance(w, QLabel) and w.buddy() is not None else "")
        m = MNEMONIC.findall(text or "")
        if m:
            seen.setdefault(m[0].lower(), []).append(text)
    return {k: v for k, v in seen.items() if len(v) > 1}


def studio(qtbot, tmp_path, lang, language):
    language(lang)
    win = build_main_window()
    qtbot.addWidget(win)
    win.workdir = Workdir(tmp_path, "ok")
    win.show()
    p = tmp_path / "song.lrc"
    p.write_text(SAMPLE_LRC, encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    qtbot.waitExposed(win)
    return win


@pytest.mark.parametrize("lang", LANGS)
def test_main_window_texts_fit(qtbot, tmp_path, language, lang):
    win = studio(qtbot, tmp_path, lang, language)
    qtbot.wait(50)
    assert clipped(win) == []
    assert mnemonic_clashes(win.statusBar()) == {}


@needs_output
@pytest.mark.parametrize("lang", LANGS)
def test_main_window_with_audio_fits(qtbot, tmp_path, language, lang):
    win = studio(qtbot, tmp_path, lang, language)
    win.transport.set_volume(0)
    win.transport.load_path(make_wav(tmp_path / "s.wav", 3.0))
    qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    qtbot.wait(50)
    assert clipped(win) == []


@pytest.mark.parametrize("lang", LANGS)
def test_export_dialog(qtbot, tmp_path, language, lang):
    from karastella_studio.export import ExportDialog

    win = studio(qtbot, tmp_path, lang, language)
    dlg = ExportDialog(win, win.document)
    qtbot.addWidget(dlg)
    dlg.show()
    qtbot.waitExposed(dlg)
    assert clipped(dlg) == []
    assert mnemonic_clashes(dlg) == {}


@pytest.mark.parametrize("lang", LANGS)
def test_calibration_dialog(qtbot, tmp_path, language, lang):
    from karastella_studio.calibration import CalibrationDialog

    win = studio(qtbot, tmp_path, lang, language)
    dlg = CalibrationDialog(win, win.transport, None)
    qtbot.addWidget(dlg)
    dlg.show()
    qtbot.waitExposed(dlg)
    assert clipped(dlg) == []
    assert mnemonic_clashes(dlg) == {}


@pytest.mark.parametrize("lang", LANGS)
def test_recovery_dialog(qtbot, tmp_path, language, lang):
    from karastella_studio import autosave

    win = studio(qtbot, tmp_path, lang, language)
    s = win.document.session
    sid = "c" * 32
    written = s.autosave_snapshot(sid, "lyrics", str(tmp_path / "song.lrc")).write(str(tmp_path))
    entries = autosave.collect(None, tmp_path)
    assert [e.path for e in entries] == [written]
    dlg = autosave.RecoveryDialog(win, entries, True, lambda e: False)
    qtbot.addWidget(dlg)
    dlg.show()
    qtbot.waitExposed(dlg)
    assert clipped(dlg) == []
    assert mnemonic_clashes(dlg) == {}
    assert karastella.autosave_peek(str(written))[0] == sid


def shown(qtbot, dlg):
    qtbot.addWidget(dlg)
    dlg.show()
    qtbot.waitExposed(dlg)
    return dlg


@pytest.mark.parametrize("lang", LANGS)
def test_m22_dialogs(qtbot, tmp_path, language, lang):
    from karastella_studio import finding, segmenting, tidy, transform
    from karastella_studio.impact import CHOOSE, ImpactPreview

    win = studio(qtbot, tmp_path, lang, language)
    s = win.document.session
    dialogs = [
        transform.TransformDialog(win, s, False, True, None),
        transform.TransformDialog(win, s, True, True, None),
        tidy.OffsetDialog(win, s, None),
        finding.FindDialog(win, win.finding),
        finding.GotoDialog(win, s),
        segmenting.SplitDialog(win, "#1", "abcd", [1, 2, 3], 1000),
    ]
    dialogs[3].set_mode(True)
    preview = ImpactPreview(win, "t")
    preview.set_rows(
        [
            {
                "line": "1",
                "where": "w",
                "before": "00:01.000",
                "after": "—",
                "result": CHOOSE,
                "lost": "—",
                "choice": "",
                "options": [("this", "x → 00:01.250", True), ("prev", "y", False), ("clear", "z", True), ("skip", "-", True)],
                "option": "this",
                "key": 0,
            }
        ],
        "",
        0,
        count=1,
    )
    dialogs.append(preview)
    for dlg in dialogs:
        shown(qtbot, dlg)
        assert clipped(dlg) == [], (lang, dlg.objectName())
        assert mnemonic_clashes(dlg) == {}, (lang, dlg.objectName())
    # 文字面板（停靠在主視窗）
    win.commands.action("view.panel.text").trigger()
    qtbot.waitUntil(win.textpanel.dock.isVisible, timeout=3000)
    qtbot.wait(50)
    assert clipped(win.textpanel.dock) == []


def test_the_checks_catch_problems(qtbot):
    # 反面對照：故意放不下、故意撞字母，檢查要抓得到
    from PySide6.QtWidgets import QHBoxLayout, QLineEdit

    root = QWidget()
    qtbot.addWidget(root)
    row = QHBoxLayout(root)
    button = QPushButton("&Export everything to a very long file name")
    button.setFixedWidth(40)
    label = QLabel("A label that is far too long for its box")
    label.setFixedWidth(30)
    other = QPushButton("&Edit")
    field = QLineEdit()
    buddy = QLabel("&Format:")
    buddy.setBuddy(field)
    for w in (button, label, other, buddy, field):
        row.addWidget(w)
    root.show()
    qtbot.waitExposed(root)
    names = {c[1] for c in clipped(root)}
    assert button.text() in names and label.text() in names
    assert set(mnemonic_clashes(root)) == {"e"}
