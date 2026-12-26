"""歌詞 ▸ 讀音 ▸ 自動推測讀音…（design/auto-reading §2.1～§2.3、§2.5）：辭典在背景載入、預覽的分區與預設勾選、
改讀音（不合規則不能勾、合規則自動勾）、套用一個復原步驟、學進我的讀音表與復原時放回、跳過區加進來、
選取的行、不是日文先問、辭典壞了說明。對話框不真的叫出來（換掉 run）。文件是合成的句子（不是歌詞）。"""

from pathlib import Path

import pytest
from karastella_qt import brand, dictionary
from karastella_qt.settings import Settings
from karastella_studio import auto_reading
from karastella_studio.app import build_main_window
from PySide6.QtCore import QEvent, QPoint, Qt
from PySide6.QtGui import QKeyEvent
from PySide6.QtWidgets import QApplication, QDialog

DICT = Path(__file__).resolve().parents[2] / "target" / "dictionary"
TEXT = "[00:01.00]今日は約束の日\n[00:05.00]空を見上げた\n[00:09.00]ラララ\n"

pytestmark = pytest.mark.skipif(not (DICT / "SHA256SUMS").is_file(), reason="沒有辭典（cargo xtask dict）")


@pytest.fixture(scope="module")
def shared_dict():
    # 整個模組共用一份（載入約一秒）
    return dictionary.Dictionary(DICT)


@pytest.fixture
def studio(qtbot, language, tmp_path, monkeypatch, shared_dict):
    language("zh-Hant-TW")
    settings = Settings(tmp_path / "config")
    win = build_main_window(config_dir=tmp_path / "config", settings=settings)
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    state = {"answer": lambda d: QDialog.DialogCode.Rejected, "seen": [], "confirm": True, "asked": [], "warned": []}

    def fake_run(d):
        state["seen"].append(d)
        return state["answer"](d)

    def fake_confirm(parent, title, text):
        state["asked"].append(text)
        return state["confirm"]

    monkeypatch.setattr(auto_reading.AutoReading, "run", staticmethod(fake_run))
    monkeypatch.setattr(auto_reading.AutoReading, "confirm", staticmethod(fake_confirm))
    monkeypatch.setattr(auto_reading.AutoReading, "warn", staticmethod(lambda p, t, text: state["warned"].append(text)))
    win.auto_reading.dict = shared_dict
    return win, settings, state, tmp_path


def open_text(qtbot, win, tmp_path, text=TEXT, name="song.lrc"):
    p = tmp_path / name
    p.write_text(text, encoding="utf-8")
    win.document.open_path(p)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)


def guess(qtbot, win, state, selection=False):
    n = len(state["seen"])
    win.auto_reading.start(selection=selection)
    qtbot.waitUntil(lambda: len(state["seen"]) > n or not win.auto_reading._waiting, timeout=30_000)
    return state["seen"][-1] if len(state["seen"]) > n else None


def rows(d):
    return {r.item["surface"]: r for r in d.rows}


def status(win):
    return win.statusBar().currentMessage()


def test_preview_sections_and_apply(qtbot, studio):
    win, _settings, state, tmp = studio
    open_text(qtbot, win, tmp)
    assert win.commands.action("lyric.reading.auto").isEnabled()
    d = guess(qtbot, win, state)
    assert d is not None and d.objectName() == "dialog.autoReading"
    r = rows(d)
    # 預設只勾把握高的
    assert r["約束"].checked and r["見上"].checked
    assert not r["今日"].checked and not r["空"].checked
    assert set(d.sections) == {"high", "mid"}
    assert d.apply_button.text() == "套用（2 項）(&A)"
    assert d.cancel_button.isDefault() and not d.apply_button.isDefault()
    assert "將補上 5 份讀音、略過 0 行" in d.summary.text()
    assert d.tree.headerItem().text(3) == "讀音"
    assert r["約束"].node.text(2) == "辭典只有一種讀法"
    assert r["今日"].node.text(2).startswith("有 ") and r["今日"].node.text(2).endswith(" 種讀法")
    # 套用
    state["answer"] = lambda dlg: QDialog.DialogCode.Accepted
    d = guess(qtbot, win, state)
    s = win.document.session
    assert status(win) == "已補上 2 份讀音。"
    assert s.auto_reading_count("ja") == 0
    assert win.commands.action("edit.undo").isEnabled()
    win.editing.undo()
    assert s.auto_reading_count("ja") == 2


def test_edit_reading_rules_and_learning(qtbot, studio):
    win, settings, state, tmp = studio
    open_text(qtbot, win, tmp)

    def answer(d):
        r = rows(d)
        # 不合規則：不能勾、寫原因
        r["空"].combo.setCurrentText("abc")
        assert not r["空"].checked
        assert not (r["空"].node.flags() & Qt.ItemFlag.ItemIsUserCheckable)
        assert r["空"].node.text(2) == "讀音僅可使用假名（平假名、片假名、長音符號）。"
        # 和原文相同也擋
        r["見上"].combo.setCurrentText("見上")
        assert not r["見上"].checked
        r["見上"].combo.setCurrentText("みあ")
        assert r["見上"].checked
        # 從候選挑第一個以外的：自動勾上、會學
        r["空"].combo.setCurrentText("から")
        assert r["空"].checked
        assert d.apply_button.text() == "套用（3 項）(&A)"
        return QDialog.DialogCode.Accepted

    state["answer"] = answer
    guess(qtbot, win, state)
    assert status(win) == "已補上 3 份讀音。"
    learned = {(e["surface"], e["reading"]): e["how"] for e in settings.readings()[0]}
    assert learned == {("空", "から"): "picked"}
    # 復原：學到的放回去（原本沒有＝拿掉）；重做：再學一次
    win.editing.undo()
    assert settings.readings()[0] == []
    win.editing.redo()
    assert [(e["surface"], e["reading"]) for e in settings.readings()[0]] == [("空", "から")]

    # 下一次：我的讀音表排第一個、這首學到的算高
    seen = {}

    def look(d):
        seen.update(rows(d))
        return QDialog.DialogCode.Rejected

    win.editing.undo()
    settings.readings_learn("空", "から", "picked", win.auto_reading._song())
    state["answer"] = look
    guess(qtbot, win, state)
    sora = seen["空"].item
    assert sora["candidates"][0] == "から" and sora["source"] == "my_table"


def test_low_needs_a_reading_first(qtbot, studio):
    win, _settings, state, tmp = studio
    # 辭典沒有的詞（合成的漢字組合）
    open_text(qtbot, win, tmp, "[00:01.00]鬱鬯麤\n")

    def answer(d):
        lows = [r for r in d.rows if r.item["confidence"] == "low"]
        assert lows, [r.item for r in d.rows]
        low = lows[0]
        assert not low.checked and low.node.text(2) == "沒有建議"
        assert not (low.node.flags() & Qt.ItemFlag.ItemIsUserCheckable)
        low.combo.setCurrentText("てすと")
        assert low.checked
        return QDialog.DialogCode.Rejected

    state["answer"] = answer
    assert guess(qtbot, win, state) is not None


def test_skipped_lines_can_be_added(qtbot, studio):
    win, _settings, state, tmp = studio
    open_text(qtbot, win, tmp)
    state["answer"] = lambda d: QDialog.DialogCode.Accepted
    guess(qtbot, win, state)

    def answer(d):
        assert d.rows == [] and set(d.sections) == {"skipped"}
        assert d.summary.text() == "這些行已有讀音；如需補上，請逐行加入。"
        assert not d.apply_button.isEnabled()
        top = d.sections["skipped"]
        assert top.childCount() == 2
        first = top.child(0)
        d.tree.setCurrentItem(first)
        d.toggle_current()
        got = rows(d)
        # 已經被讀音蓋住的「約束」不再出現；其他漢字補得上
        assert "約束" not in got and "今日" in got
        assert d.sections["skipped"].childCount() == 1
        return QDialog.DialogCode.Rejected

    state["answer"] = answer
    guess(qtbot, win, state)


@pytest.mark.parametrize("what", ["line", "section"])
def test_clicking_the_checkbox_of_a_skipped_line_adds_it(qtbot, studio, what):
    """滑鼠點跳過區的勾選框：清單會重建，不能在 Qt 還在處理那一項時就清掉（會讓整個程式當掉）。"""
    win, _settings, state, tmp_path = studio
    lines = "".join(f"[00:{i:02}.00]空を見る{i}\n[00:{i:02}.00]そらをみる{i}\n" for i in range(1, 9))
    open_text(qtbot, win, tmp_path, lines + "[00:20.00]約束の日\n")
    left, during = [], []

    def answer(d):
        d.show()
        qtbot.waitExposed(d)
        left.append(len(d.preview["skipped"]))
        # 接在程式自己的處理後面：這時勾選的通知還沒結束，清單要還是原來那一份
        d.tree.itemChanged.connect(lambda _n, _c: during.append(len(d.preview["skipped"])))
        top = d.sections["skipped"]
        node = top.child(0) if what == "line" else top
        d.tree.scrollToItem(node)
        rect = d.tree.visualItemRect(node)
        node = top = None  # 之後清單會重建，不留著舊的項目
        for x in range(rect.left() + 4, rect.left() + 60, 4):
            # 勾選框的位置照外觀不同：從左邊往右點到有反應為止
            qtbot.mouseClick(d.tree.viewport(), Qt.MouseButton.LeftButton, pos=QPoint(x, rect.center().y()))
            qtbot.wait(20)
            if len(d.preview["skipped"]) != left[0]:
                break
        left.append(len(d.preview["skipped"]))
        return QDialog.DialogCode.Rejected

    state["answer"] = answer
    guess(qtbot, win, state)
    assert during and during[0] == 8
    assert left == ([8, 7] if what == "line" else [8, 0])


def test_selection_and_keys(qtbot, studio):
    win, _settings, state, tmp = studio
    open_text(qtbot, win, tmp)
    s = win.document.session
    second = s.rows(1, 2)[0]
    win.editing.on_click(second[1], second[2], "head")
    jumped = []

    def answer(d):
        assert set(rows(d)) == {"空", "見上"}
        d._jump = lambda t, ln: jumped.append(ln)
        d.tree.setFocus()
        node = rows(d)["空"].node
        d.tree.setCurrentItem(node)
        # Enter＝跳到那一行，不按到預設按鈕
        QApplication.sendEvent(d.tree, QKeyEvent(QEvent.Type.KeyPress, Qt.Key.Key_Return, Qt.KeyboardModifier.NoModifier))
        assert jumped == [second[2]] and d.result() == 0
        # Space 切換勾選
        QApplication.sendEvent(d.tree, QKeyEvent(QEvent.Type.KeyPress, Qt.Key.Key_Space, Qt.KeyboardModifier.NoModifier))
        assert rows(d)["空"].checked
        # 讀音框的 Esc：放棄這次輸入、不關對話框
        combo = rows(d)["空"].combo
        combo.lineEdit().setText("ああ")
        QApplication.sendEvent(combo.lineEdit(), QKeyEvent(QEvent.Type.KeyPress, Qt.Key.Key_Escape, Qt.KeyboardModifier.NoModifier))
        assert combo.currentText() == "そら" and rows(d)["空"].reading == "そら" and rows(d)["空"].checked
        menu = d.build_context_menu()
        names = [a.objectName() for a in menu.actions() if a.objectName()]
        assert names == [
            "autoReading.jump",
            "autoReading.toggle",
            "autoReading.edit",
            "autoReading.checkSection",
            "autoReading.uncheckSection",
            "autoReading.checkAll",
            "autoReading.highOnly",
        ]
        d.check_all()
        assert all(r.checked for r in d.rows)
        d.check_high_only()
        assert [r.item["surface"] for r in d.rows if r.checked] == ["見上"]
        return QDialog.DialogCode.Rejected

    state["answer"] = answer
    guess(qtbot, win, state, selection=True)


def test_not_japanese_asks_first(qtbot, studio):
    win, _settings, state, tmp = studio
    open_text(qtbot, win, tmp, "[00:01.00]今天天氣很好\n[00:03.00]我們一起去散步\n")
    state["confirm"] = False
    assert guess(qtbot, win, state) is None
    assert state["asked"] == ["這首歌似乎不是日文，漢字將以日文推測讀音。仍要推測嗎？"]


def test_broken_dictionary_is_explained(qtbot, studio, tmp_path):
    win, _settings, state, tmp = studio
    open_text(qtbot, win, tmp)
    win.auto_reading.dict = dictionary.Dictionary(tmp_path / "no-dictionary")
    assert guess(qtbot, win, state) is None
    # 產品名稱由翻譯函式代入（docs/design/branding.md）
    assert state["warned"] == [f"辭典檔已毀損或不完整，請重新安裝 {brand.IN_SENTENCE}。"]


# ------------------------------------------------------------------ 提示列（§2.4）


def prompt_shown(win):
    doc = win.document
    return doc.prompt.isVisible() and doc.prompt_auto.isVisible() and doc.prompt_auto_skip.isVisible()


def test_prompt_offers_and_runs_whole_song(qtbot, studio):
    win, _settings, state, tmp = studio
    open_text(qtbot, win, tmp)
    qtbot.waitUntil(lambda: prompt_shown(win), timeout=5000)
    assert win.document.prompt_text.text() == "這首歌有 2 行日文尚未標注讀音。要自動推測嗎？（推測結果經您確認後才會套用）"
    names = [a.objectName() for a in win.prompt_menu().actions() if a.objectName()]
    assert "lyric.reading.auto" in names
    # 選取的是第二行，但提示列是整首
    s = win.document.session
    second = s.rows(1, 2)[0]
    win.editing.on_click(second[1], second[2], "head")
    n = len(state["seen"])
    win.document.prompt_auto.click()
    qtbot.waitUntil(lambda: len(state["seen"]) > n, timeout=30_000)
    assert not win.document.prompt.isVisible()
    assert {"約束", "空"} <= set(rows(state["seen"][-1]))


def test_skip_this_song_is_remembered(qtbot, studio):
    win, settings, _state, tmp = studio
    open_text(qtbot, win, tmp)
    qtbot.waitUntil(lambda: prompt_shown(win), timeout=5000)
    win.document.prompt_auto_skip.click()
    assert not win.document.prompt.isVisible()
    assert not win.document.session.auto_reading_ask()
    assert status(win).startswith("此曲將不再詢問是否自動推測讀音")
    import json

    key = json.loads(win.document.session.song_record_key())
    assert settings.record("lyrics", key)["auto_reading"] == {"ask": False}
    # 同一首再開：不問
    open_text(qtbot, win, tmp)
    qtbot.wait(100)
    assert not win.document.session.auto_reading_ask()
    assert not win.document.prompt_auto.isVisible()


def test_reminder_never_and_one_prompt_at_a_time(qtbot, studio):
    win, settings, _state, tmp = studio
    # 有辨識結果的檔（同時開始、認不出的一組）：辨識那一則先出，關掉才出這一則
    mixed = "[00:01.00]今日は約束の日\n[00:03.00]空を見上げた\n[00:05.00]夜の街を歩く\n[00:07.00]明日の朝\n[00:07.00]Tomorrow morning\n"
    open_text(qtbot, win, tmp, mixed, "mixed.lrc")
    doc = win.document
    qtbot.waitUntil(lambda: doc.prompt.isVisible(), timeout=5000)
    qtbot.wait(50)
    assert not doc.prompt_auto.isVisible()
    doc.prompt.findChild(type(doc.prompt_auto), "promptBar.close").click()
    qtbot.waitUntil(lambda: prompt_shown(win), timeout=5000)
    assert doc.prompt_text.text().startswith("這首歌有 4 行日文")
    # 提醒頁設成「不再顯示」：不問
    assert settings.save({"reminders.auto_reading": "never"}).ok
    open_text(qtbot, win, tmp, TEXT, "other.lrc")
    qtbot.wait(100)
    assert not doc.prompt_auto.isVisible()


def test_closing_the_window_while_the_dictionary_loads(qtbot, language, tmp_path):
    """載入到一半關掉主視窗：辭典是整個程式共用的，載好（或失敗）時不去動已經關掉的視窗。"""
    import shiboken6

    class Slow:
        """載到一半的辭典：什麼時候好由測試決定。"""

        engine = None
        loading = True

        def request(self, ok, bad):
            self.ok, self.bad = ok, bad

        def progress(self):
            return 0.0

        def cancel(self):
            pass

    language("zh-Hant-TW")
    win = build_main_window(config_dir=tmp_path / "config", settings=Settings(tmp_path / "config"))
    win.show()
    open_text(qtbot, win, tmp_path)
    slow = win.auto_reading.dict = Slow()
    win.auto_reading.start(selection=False)
    assert win.auto_reading._waiting
    ok, bad = slow.ok, slow.bad
    shiboken6.delete(win)
    ok(object())
    bad("broken", "x")
