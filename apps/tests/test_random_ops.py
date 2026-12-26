"""隨機下指令：選單上不碰檔案、剪貼簿與別的程式的指令都下得到，隨機點單位、選範圍、改東西，看有沒有例外、歌詞表和文件對不對得上；
最後全部復原要回到一開始的樣子，全部重做要回到復原之前。另一項載入靜音的音檔，隨機打點（打點模式、全螢幕快速打點）。

對話框不真的打開：建好之後隨機當作按了「確定」或「取消」。種子固定，沒過時寫出最後幾個指令。歌詞是合成的。
"""

import json
import os
import random

import pytest
from karastella_studio.app import build_main_window
from karastella_studio.multisel import merged_range
from PySide6.QtCore import QCoreApplication
from PySide6.QtWidgets import QDialog, QInputDialog, QMessageBox
from test_transport import make_wav, needs_output


def seeds(usual):
    """要跑哪些種子：平常是固定的幾個；長時間跑時用 KARASTELLA_RANDOM_SEEDS=100-400。"""
    span = os.environ.get("KARASTELLA_RANDOM_SEEDS", "")
    if not span:
        return usual
    first, _, last = span.partition("-")
    return range(int(first), int(last or first) + 1)


SAMPLE = """[ti:合成測試]
[ar:甲、乙]
[00:01.00]男：<00:01.00>春<00:01.40>の<00:01.80>海<00:02.20>と<00:02.60>空<00:03.00>
[00:01.00]春天的海與天空
[00:03.50]女：<00:03.50>あ<00:03.80>い<00:04.10>う　<00:04.40>え<00:04.70>お<00:05.00>
[00:03.50]一二三四五
[00:05.50]<00:05.50>one <00:06.00>two <00:06.50>three<00:07.00>
[00:07.50]
[00:12.00]全：<00:12.00>光<00:12.50>る<00:13.00>窓<00:13.50>辺<00:14.00>
[00:12.00]發光的窗邊
[00:14.50]<00:14.50>あ<00:14.80>い<00:15.10>う<00:15.40>
[00:15.50]沒有逐字時間的一行
[00:18.00]<00:18.00>最<00:18.50>後<00:19.00>の<00:19.50>行<00:20.00>
@Ruby1=春,はる
@Ruby2=海,うみ
@Ruby3=空,そら
@Ruby4=光,ひか
"""

# 不下的：檔案與別的程式、系統剪貼簿、整個程式的外觀與語言、全螢幕、要音訊或量測的
SKIP = (
    "file.", "help.", "tools.launchLyrics", "tools.repairShortcuts", "tools.batch", "tools.alignVersions", "tools.plugins",
    "edit.copy", "edit.cut", "edit.paste", "view.appearance.", "view.fullScreen", "view.preview.settings", "view.preview.look.edit",
    "play.calibrate", "play.click", "lyric.reading.import", "view.sourceMode",
)
STEPS = 250


def content(win):
    """每一列的內容（識別碼、文字、時間、讀音、演唱者）與整份文件（讀音每一段的時間也在裡面）。
    讀音的顯示方式、隱藏的軌是檢視，不屬於復原：比之前先調成一樣。"""
    s = win.document.session
    win.commands.action("view.reading.ruby").trigger()
    for t in list(s.hidden_tracks()):
        s.set_track_hidden(t, False)
    doc = json.loads(s._ir_json())
    doc.pop("next_id")  # 用過的識別碼不重用，復原時不倒退
    return s.rows(0, s.row_count()), doc


def opened(qtbot, language, tmp_path, monkeypatch, rng, log):
    """開好歌詞的主視窗；對話框一律隨機當作按了哪一個。"""
    language("zh-Hant-TW")

    def answer(dialog):
        log.append(f"（{type(dialog).__name__}）")
        if isinstance(dialog, QMessageBox):
            buttons = [dialog.standardButton(b) for b in dialog.buttons()]
            return rng.choice([b for b in buttons if b != QMessageBox.StandardButton.NoButton] or [QMessageBox.StandardButton.Cancel])
        return rng.choice([QDialog.DialogCode.Accepted, QDialog.DialogCode.Rejected])

    monkeypatch.setattr(QDialog, "exec", answer)
    texts = ["", "00:03.20", "00:16.00", "abc", "春 夏", "12"]
    monkeypatch.setattr(QInputDialog, "getText", staticmethod(lambda *a, **k: (rng.choice(texts), rng.random() < 0.6)))
    monkeypatch.setattr(QInputDialog, "getDouble", staticmethod(lambda *a, **k: (1.25, rng.random() < 0.6)))
    from karastella_qt import plain

    for name in ("warning", "information", "question"):
        monkeypatch.setattr(plain, name, lambda *a, **k: rng.choice([QMessageBox.StandardButton.Yes, QMessageBox.StandardButton.No]))
    monkeypatch.setattr(plain, "confirm", lambda *a, **k: rng.random() < 0.5)

    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    lrc = tmp_path / "song.lrc"
    lrc.write_text(SAMPLE, encoding="utf-8")
    win.document.open_path(lrc)
    # 平常不到一秒；長時間跑時硬碟可能正忙
    qtbot.waitUntil(lambda: not win.document.busy, timeout=60_000)
    return win


def drawn_range(session):
    """核心的範圍照歌詞表記的樣子：{行: 選到的幾段}，沒有選到的行不列。"""
    got = merged_range(session)
    return {} if got is None else {line: spans for line, spans in got[1].items() if spans}


def stepper(qtbot, win, log):
    """做一步：記下來、不准有例外、歌詞表的列數要和文件一樣。"""
    s = win.document.session

    def step(what, run):
        log.append(what)
        with qtbot.captureExceptions() as raised:
            run()
            QCoreApplication.processEvents()
        assert not raised, (what, raised, log[-15:])
        assert win.document.table.model().rowCount() == s.row_count(), (what, log[-15:])
        # 標示的那一行＝核心選取的那一行，而且看得到（不然「刪除行」會作用在別行）
        core, mark = s.selection, win.document.table.model_.selection
        assert (core and tuple(core[:3])) == (mark and tuple(mark[:3])), (what, core, mark, log[-15:])
        assert core is None or s.row_of(core[0], core[1]) is not None, (what, core, log[-15:])
        # 畫的範圍＝核心的範圍（含多段）
        assert win.document.table.model_.range == drawn_range(s), (what, win.document.table.model_.range, log[-15:])

    return step


def finish(win, start, step, log):
    """最後一個動作要是「改」（停在復原到一半時，重做會多做到後面）；全部復原＝一開始，全部重做＝復原之前。"""
    s = win.document.session
    if s.row_count():
        first = s.rows(0, 1)[0]
        step("click", lambda: win.editing.on_click(first[1], first[2], "head"))
    step("lyric.insertLine.below", win.commands.action("lyric.insertLine.below").trigger)
    edited = content(win)
    for _ in range(4 * STEPS):
        if s.undo() is None:
            break
    assert content(win) == start, log[-15:]
    for _ in range(4 * STEPS):
        if s.redo() is None:
            break
    assert content(win) == edited, log[-15:]


@pytest.mark.parametrize("seed", seeds([1, 2, 3, 4]))
def test_random_commands_keep_the_table_and_undo_right(qtbot, language, tmp_path, monkeypatch, seed):
    rng, log = random.Random(seed), []
    win = opened(qtbot, language, tmp_path, monkeypatch, rng, log)
    s, reg, step = win.document.session, win.commands, stepper(qtbot, win, log)
    ids = sorted(i for i in reg.ids() if not i.startswith(SKIP) and i not in ("edit.undo", "edit.redo"))
    assert len(ids) > 120, ids
    start = content(win)

    def click():
        rows = s.rows(0, s.row_count())
        if rows:
            r = rng.choice(rows)
            win.editing.on_click(r[1], r[2], rng.choice(["head", *range(len(r[7]))]))

    for _ in range(STEPS):
        x = rng.random()
        if x < 0.35:
            step("click", click)
        elif x < 0.42:
            step(*rng.choice([("edit.undo", reg.action("edit.undo").trigger), ("edit.redo", reg.action("edit.redo").trigger)]))
        else:
            i = rng.choice(ids)
            step(i, reg.action(i).trigger)
    finish(win, start, step, log)


@needs_output
@pytest.mark.parametrize("seed", seeds([1, 2, 3]))
def test_random_tapping_keeps_the_table_and_undo_right(qtbot, language, tmp_path, monkeypatch, seed):
    """有音檔時的打點：編輯器的打點模式與全螢幕快速打點輪流進出，隨機打點（含邊打邊切）、移游標、點單位、這一行重來、
    換對象、變速、循環、跳轉、復原與重做。"""
    from karastella_studio.quicktap import TARGETS, QuickTap

    rng, log = random.Random(seed), []

    def show(page_of):
        # 不蓋住整個螢幕
        page_of.page.resize(1280, 800)
        page_of.page.show()

    monkeypatch.setattr(QuickTap, "show_page", show)
    win = opened(qtbot, language, tmp_path, monkeypatch, rng, log)
    win.transport.set_volume(0)
    win.transport.load_path(make_wav(tmp_path / "s.wav", 24.0))
    qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    s, reg, step = win.document.session, win.commands, stepper(qtbot, win, log)
    tap, quick = win.tapping, win.quick_tap
    start = content(win)
    counts = {"打點": 0, "重來": 0}

    def stamp(split=False):
        before = s.revision
        tap.stamp(split=split)
        counts["打點"] += s.revision != before

    def again():
        before = s.revision
        quick.restart_line()
        counts["重來"] += s.revision != before

    for _ in range(STEPS):
        if not tap.active:
            step(*rng.choice([("tag.tapMode", reg.action("tag.tapMode").trigger), ("tag.quickTap", reg.action("tag.quickTap").trigger)]))
            if not win.transport.playing:
                step("play.toggle", reg.action("play.toggle").trigger)
        x = rng.random()
        if x < 0.45:
            step("stamp", stamp)
        elif x < 0.50:
            step("stamp split", lambda: stamp(split=True))
        elif x < 0.62:
            way = rng.choice(["up", "down", "left", "right"])
            step(f"move {way}", lambda w=way: tap.move(w))
        elif x < 0.70:
            i = rng.choice(["edit.undo", "edit.redo"])
            step(i, reg.action(i).trigger)
        elif x < 0.76:
            name = rng.choice(TARGETS)
            step(f"target {name}", lambda n=name: tap.set_target(n))
        elif x < 0.80:
            ms = rng.randrange(0, 20_000)
            step(f"seek {ms}", lambda m=ms: win.transport.seek(m))
        elif x < 0.83:
            step("play.toggle", reg.action("play.toggle").trigger)
        elif not quick.active:
            # 打點模式開著時也進得去全螢幕；結束後回到打點模式
            step(*rng.choice([("tag.quickTap", reg.action("tag.quickTap").trigger), ("tag.tapMode", reg.action("tag.tapMode").trigger)]))
        elif x < 0.89:
            step("restart line", again)
        elif x < 0.95:
            at = rng.randrange(0, 9), rng.randrange(0, 5)
            step(f"unit {at}", lambda a=at: quick._unit(*a))
        elif x < 0.98:
            step(*rng.choice([("speed", quick._cycle_speed), ("loop", quick._loop)]))
        else:
            step("exit", quick.exit)
        # 讓播放往前走一點，打點的時間才不會都一樣
        qtbot.wait(rng.choice([0, 5, 20]))
    if quick.active:
        step("exit", quick.exit)
    if tap.active:
        step("tag.tapMode", reg.action("tag.tapMode").trigger)
    step("play.stop", reg.action("play.stop").trigger)
    assert counts["打點"] > 20 and counts["重來"] > 0, counts
    finish(win, start, step, log)
