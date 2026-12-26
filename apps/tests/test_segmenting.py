"""切分的指令（studio-ui §2.2「歌詞 ▸ 切分」、§3.2 S1／S2；design/tap-flow §5；dialogs §2 的影響預覽）。

對話框不真的叫出來等人按：把 `Segmenting.run` 換成直接操作再回傳結果。文字是合成的假名，不是歌詞。
"""

import pytest
from karastella_studio import segmenting
from karastella_studio.app import build_main_window
from karastella_studio.context_menus import UNIT, build
from PySide6.QtCore import Qt
from PySide6.QtWidgets import QDialog
from test_transport import make_wav, needs_output

# 第一行讀入時就有逐字時間（算手動切好的）；第二行只有行頭；第三行只有行頭、會被規則重切
LYRICS = "[00:01.00]<00:01.00>た<00:01.30>い<00:02.00>\n[00:03.00]かきくけ\n[00:05.00]なった\n"


def open_window(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    lrc = tmp_path / "song.lrc"
    lrc.write_text(LYRICS, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    table = win.document.table
    table.setFocus()
    qtbot.waitUntil(table.hasFocus, timeout=3000)
    return win


def units(win, k):
    s = win.document.session
    return [u[1] for u in s.rows(0, s.row_count())[k][7]]


def select(win, k, station):
    row = win.document.session.rows(k, k + 1)[0]
    win.editing.on_click(row[1], row[2], station)


@pytest.fixture
def dialogs(monkeypatch):
    """`seen` 收到每個對話框；`answer(dlg)` 決定怎麼回（預設取消）。"""
    state = {"seen": [], "answer": lambda d: QDialog.DialogCode.Rejected}

    def run(d):
        state["seen"].append(d)
        return state["answer"](d)

    monkeypatch.setattr(segmenting.Segmenting, "run", staticmethod(run))
    return state


def test_split_dialog_and_merge_key(qtbot, language, tmp_path, dialogs):
    win = open_window(qtbot, language, tmp_path)
    table = win.document.table
    select(win, 1, 0)
    reg = win.commands
    assert reg.action("lyric.seg.split").isEnabled()

    def pick(d):
        # 第二個與第三個字之間：游標移到第 2 個分割點，Space 切換；結果預覽照著變
        d.show()
        strip = d.strip
        qtbot.keyClick(strip, Qt.Key.Key_Right)
        qtbot.keyClick(strip, Qt.Key.Key_Space)
        assert "［かき —］［くけ —］" in d.result_label.text()
        # 跟真的按「確定」一樣把對話框收掉（留著的話 macOS 上它是作用中的視窗，之後的按鍵送不到主視窗）
        d.hide()
        return QDialog.DialogCode.Accepted

    dialogs["answer"] = pick
    qtbot.keyClick(table, Qt.Key.Key_S)
    assert len(dialogs["seen"]) == 1 and dialogs["seen"][0].objectName() == "dialog.split"
    assert units(win, 1) == ["かき", "くけ"]
    undo = reg.action("edit.undo")
    assert "分割單位" in undo.text() and "第 2 行" in undo.text()
    # M：合併回去（沒有丟失，直接套用、不開預覽）
    # （M 是歌詞表的快捷鍵：等對話框收起後焦點回到表上；macOS 的切換是非同步的）
    qtbot.waitUntil(table.hasFocus, timeout=3000)
    qtbot.keyClick(table, Qt.Key.Key_M)
    assert units(win, 1) == ["かきくけ"] and len(dialogs["seen"]) == 1
    # 取消對話框：什麼都不改
    dialogs["answer"] = lambda d: QDialog.DialogCode.Rejected
    qtbot.keyClick(table, Qt.Key.Key_S)
    assert units(win, 1) == ["かきくけ"]
    # 只有一個字的單位：分割停用
    win.editing.run(lambda s: s.undo())
    select(win, 0, 0)
    assert units(win, 0) == ["た", "い"]
    assert not reg.action("lyric.seg.split").isEnabled()


def test_merge_that_loses_a_time_previews_first(qtbot, language, tmp_path, dialogs):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    select(win, 0, 1)
    # 與前一單位合併：「い」的 1.300 會丟 → 先開影響預覽；取消就不改
    reg.action("lyric.seg.mergePrev").trigger()
    d = dialogs["seen"][-1]
    assert d.objectName() == "dialog.impact"
    assert "將捨棄 1 個時間" in d.apply_button.text() and d.cancel.isDefault() and not d.apply_button.isDefault()
    assert d.tree.topLevelItemCount() == 1 and "00:01.300" in d.tree.topLevelItem(0).text(5)
    assert units(win, 0) == ["た", "い"]
    # Enter 在清單上是跳至位置，不按到套用
    d.show()
    d.tree.setFocus()
    qtbot.keyClick(d.tree, Qt.Key.Key_Return)
    assert d.isVisible() and d.result() == 0
    d.close()
    # 跳至位置選到了改動的第一個單位；選回「い」再套用
    assert win.document.session.selection[2] == 0
    select(win, 0, 1)
    dialogs["answer"] = lambda d: QDialog.DialogCode.Accepted
    reg.action("lyric.seg.mergePrev").trigger()
    assert units(win, 0) == ["たい"]
    assert "合併單位" in reg.action("edit.undo").text()
    reg.action("edit.undo").trigger()
    assert units(win, 0) == ["た", "い"]


def test_merging_different_parts_asks_which_to_keep(qtbot, language, tmp_path, dialogs):
    """合併的單位聲部不同：一項一列，選留哪一個的（預設起點字那一個）；選了照選的套用，一步復原。"""
    win = open_window(qtbot, language, tmp_path)
    reg, s = win.commands, win.document.session
    select(win, 1, 0)
    # 先切成兩個單位
    text = units(win, 1)[0]
    assert s.seg_apply("split", at=[len(text[:1].encode("utf-8"))])[0] == "applied"
    win.document.table.model_.reset_rows()
    n = len(units(win, 1))
    assert n >= 2, units(win, 1)
    select(win, 1, 1)
    reg.action("lyric.mark.part.backing").trigger()
    part = lambda: s.mark_state()["part"]  # noqa: E731
    before = part()
    seen = {}

    def pick(d):
        rows = [d.tree.topLevelItem(i) for i in range(d.tree.topLevelItemCount())]
        row = next(r for r in rows if d.tree.itemWidget(r, 6) is not None)
        box = d.tree.itemWidget(row, 6)
        seen["options"] = [box.itemText(i) for i in range(box.count())]
        assert box.currentIndex() == 0
        box.setCurrentIndex(1)
        box.activated.emit(1)
        qtbot.wait(50)
        row = next(r for r in (d.tree.topLevelItem(i) for i in range(d.tree.topLevelItemCount())) if d.tree.itemWidget(r, 6) is not None)
        assert d.tree.itemWidget(row, 6).currentIndex() == 1
        return QDialog.DialogCode.Accepted

    dialogs["answer"] = pick
    select(win, 1, 0)
    reg.action("lyric.seg.merge").trigger()
    assert len(units(win, 1)) == n - 1
    assert len(seen["options"]) == 2 and "伴唱" in seen["options"][1]
    select(win, 1, 0)
    assert part() == before
    reg.action("edit.undo").trigger()
    assert len(units(win, 1)) == n


def test_resegment_all_previews_and_respects_manual_lines(qtbot, language, tmp_path, dialogs):
    win = open_window(qtbot, language, tmp_path)
    reg = win.commands
    seen = {}

    def look(d):
        seen["rows"] = d.tree.topLevelItemCount()
        seen["summary"] = d.summary.text()
        # 勾「手動調整過的行也重切」：第一行也算進來——Studio 預設雙母音併前（PV-160），たい 照規則是一拍，會變 → 多一列
        box = d.findChild(type(d.only_losses), "reseg.includeManual")
        box.setChecked(True)
        seen["rows_manual"] = d.tree.topLevelItemCount()
        box.setChecked(False)
        return QDialog.DialogCode.Accepted

    dialogs["answer"] = look
    reg.action("lyric.seg.resegAll").trigger()
    # 第二行（かきくけ → か き く け）與第三行（なった → なっ た）；第一行是讀入的逐字檔，略過
    assert seen["rows"] == 2 and "略過 1 行手動調整過的" in seen["summary"]
    assert seen["rows_manual"] == 3
    assert units(win, 1) == ["か", "き", "く", "け"] and units(win, 2) == ["なっ", "た"]
    assert "依規則重切（2 行）" in reg.action("edit.undo").text()
    # 再重切一次：其他行沒有要改的；第一行（手動調整過的 た い）照 Studio 預設的雙母音併前會變（PV-160），
    # 所以還是開預覽讓你勾「手動調整過的行也重切」，清單是空的；取消就什麼都不動
    n = len(dialogs["seen"])
    dialogs["answer"] = lambda d: QDialog.DialogCode.Rejected
    reg.action("lyric.seg.resegAll").trigger()
    assert len(dialogs["seen"]) == n + 1 and dialogs["seen"][-1].tree.topLevelItemCount() == 0
    assert units(win, 0) == ["た", "い"]
    reg.action("edit.undo").trigger()
    assert units(win, 1) == ["かきくけ"] and units(win, 2) == ["なった"]


def test_context_menu_items(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    # 子選單（停留字元補完 ▸）的項目沒有物件名稱：只比指令
    names = [a.objectName() for a in build(win, UNIT).actions() if not a.isSeparator() and a.objectName()]
    assert names[-6:] == ["lyric.seg.merge", "lyric.seg.mergePrev", "lyric.seg.split", "edit.copy", "edit.copyTimes", "edit.pasteTimes"]
    seg_menu = win.menus["menu.lyric.seg"]
    ids = [a.objectName() for a in seg_menu.actions() if not a.isSeparator()]
    assert ids == ["lyric.seg.merge", "lyric.seg.mergePrev", "lyric.seg.split", "lyric.seg.resegLine", "lyric.seg.resegAll", "lyric.seg.kanaMerge", "lyric.seg.rules"]


@needs_output
def test_disabled_in_tap_mode(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    win.transport.set_volume(0)
    win.transport.load_path(make_wav(tmp_path / "s.wav", 6.0))
    qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    table = win.document.table
    select(win, 1, 0)
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    assert win.tapping.active
    for cid in segmenting.IDS:
        assert not win.commands.action(cid).isEnabled()
    # M 沒有作用
    qtbot.keyClick(table, Qt.Key.Key_M)
    assert units(win, 1) == ["かきくけ"]
    qtbot.keyClick(table, Qt.Key.Key_Escape)
    assert win.commands.action("lyric.seg.merge").isEnabled()


def test_changing_the_rules_only_affects_later_segmentation(qtbot, language, tmp_path, monkeypatch):
    """修改切分規則（studio-ui §2.4）：既有的行不自動重切；之後的重切才照新規則。"""
    from karastella_qt.settings import Settings

    monkeypatch.setattr(segmenting.Segmenting, "run", staticmethod(lambda d: QDialog.DialogCode.Accepted))

    language("zh-Hant-TW")
    settings = Settings(tmp_path / "config")
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.show()
    lrc = tmp_path / "song.lrc"
    lrc.write_text("[00:01.00]なった\n", encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    row = win.document.session.rows(0, 1)[0]
    win.editing.on_click(row[1], row[2], "head")
    win.commands.action("lyric.seg.resegLine").trigger()
    s = win.document.session

    def cut():
        return [u[1] for u in s.rows(0, 1)[0][7]]

    assert cut() == ["なっ", "た"]
    revision = s.revision
    # 促音不併前：存設定不會動到既有的行
    assert settings.save({"editor.segment_rules": {"sokuon": False}}).ok
    assert cut() == ["なっ", "た"] and s.revision == revision
    # 之後重切本行才照新規則
    win.commands.action("lyric.seg.resegLine").trigger()
    assert cut() == ["な", "っ", "た"]


def test_kana_merge_joins_moraic_nasals_and_vowels(qtbot, language, tmp_path, dialogs):
    """合併 ん 與拉長的母音：已經一字一格的行，只把 ん 與拉長的母音、雙母音併進前一拍；
    丟的時間先開影響預覽；一步復原。Studio 的切分規則預設都開（PV-160）。"""
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.show()
    lrc = tmp_path / "kana.lrc"
    lrc.write_text("[00:01.00]<00:01.00>も<00:01.30>ん<00:01.60>だ<00:01.90>い<00:02.20>\n", encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    reg = win.commands
    seen = {}

    def look(d):
        seen["rows"] = d.tree.topLevelItemCount()
        return QDialog.DialogCode.Accepted

    dialogs["answer"] = look
    select(win, 0, "head")
    reg.action("lyric.seg.kanaMerge").trigger()
    assert seen["rows"] >= 1, "會丟時間：先開預覽"
    assert units(win, 0) == ["もん", "だい"]
    assert "合併 ん 與拉長的母音" in reg.action("edit.undo").text()
    # 再一次：沒有要合併的，只在狀態列說
    reg.action("lyric.seg.kanaMerge").trigger()
    assert "沒有可合併的" in win.statusBar().currentMessage()
    reg.action("edit.undo").trigger()
    assert units(win, 0) == ["も", "ん", "だ", "い"]

