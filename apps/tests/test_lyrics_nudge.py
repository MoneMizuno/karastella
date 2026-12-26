"""桌面歌詞的時間微調（design/offset-nudge）：互動模式右上角的一小組、小選單、點一下對齊、記住這首、加到全域。

不開管道、不連播放器：直接呼叫 `on_track`／`on_state`／`on_seek`（同 test_lyrics_stop_play）；按鈕用滑鼠點在桌面歌詞自己的視窗上。
歌詞是合成的假名。
"""

import os

import karastella
import pytest

# 播放器送的路徑：照這個平台的寫法，檔案不必存在
MUSIC = os.path.join(os.path.abspath(os.sep), "Music")

# 1.000、3.000、20.000 三句（3 與 20 之間是長間奏）
LRC = (
    "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n"
    "[00:03.00]<00:03.00>う<00:03.50>え<00:04.00>\n"
    "[00:20.00]<00:20.00>お<00:21.00>\n"
)


@pytest.fixture
def lyr(qapp, tmp_path):
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings

    wd = tmp_path / "wd"
    wd.mkdir()
    (wd / "song.lrc").write_text(LRC, encoding="utf-8")
    x = Lyrics(Settings(tmp_path / "config"), None, None, tmp_path / "config", workdir=wd, tray=False)
    x.set_visible(True)
    yield x
    x.close()


def seek(qtbot, lyr, ms):
    """暫停中跳到 ms（播放器送的 seek），等畫面的位置跟上。"""
    lyr.on_seek(float(ms), karastella.mono_ms())
    qtbot.waitUntil(lambda: abs(lyr.presenter.follower.displayed(lyr.presenter.clock()) - ms) < 5, timeout=3000)


def click(qtbot, lyr, name):
    from PySide6.QtCore import QPoint, Qt
    from PySide6.QtQuick import QQuickItem
    from PySide6.QtTest import QTest

    item = lyr.overlay.host.root.findChild(QQuickItem, name)
    assert item is not None and item.isVisible(), name
    p = item.mapToScene(item.boundingRect().center())
    QTest.mouseClick(lyr.overlay.view, Qt.MouseButton.LeftButton, Qt.KeyboardModifier.NoModifier, QPoint(int(p.x()), int(p.y())))
    qtbot.wait(50)


def prop(lyr, name):
    return lyr.overlay.host.root.property(name)


def test_nudge_cluster_menu_align_remember_and_global(qtbot, lyr):
    lyr.on_track({"path": os.path.join(MUSIC, "song.wav"), "title": "Song"})
    qtbot.waitUntil(lambda: lyr.display is not None, timeout=5000)
    lyr.on_state("pause", karastella.mono_ms())
    seek(qtbot, lyr, 3150)
    # 一般的透明 KTV：什麼都不多畫
    from PySide6.QtQuick import QQuickItem

    assert not lyr.overlay.host.root.findChild(QQuickItem, "nudge").isVisible()
    lyr.reg.action("lyrics.interactive").trigger()
    qtbot.waitUntil(lambda: lyr.overlay.interactive, timeout=2000)
    assert prop(lyr, "nudgeText") == "微調 0 ms"
    assert prop(lyr, "nudgeAlignText") == "對齊…"
    # ＋：每次 50 ms，浮出提示
    click(qtbot, lyr, "nudge_plus")
    assert lyr.adjust_ms == 50
    assert prop(lyr, "nudgeText") == "微調 +50 ms"
    assert prop(lyr, "nudgeToast") == "微調 +50 ms（全域 0 ms）"
    click(qtbot, lyr, "nudge_minus")
    click(qtbot, lyr, "nudge_minus")
    assert lyr.adjust_ms == -50
    assert prop(lyr, "nudgeText") == "微調 \u221250 ms"
    # 目前值：小選單（±10 細修、歸零、記住這首、加到全域、說明）
    click(qtbot, lyr, "nudge_value")
    qtbot.waitUntil(lambda: lyr.nudge.menu.isVisible(), timeout=2000)
    ids = [a.objectName() or a.property("cmd") for a in lyr.nudge.menu.actions() if not a.isSeparator()]
    assert len(ids) == 6
    lyr.nudge.menu.close()
    lyr.reg.action("lyrics.adjust.plus10").trigger()
    assert lyr.adjust_ms == -40
    # 點一下對齊：第一下準備、第二下就是那一刻（歌曲 3.150 → 第 2 句 3.000，偏移 150）
    click(qtbot, lyr, "nudge_align")
    assert lyr.nudge.aligning and prop(lyr, "nudgeAlignText") == "按下去" and prop(lyr, "nudgeAligning")
    click(qtbot, lyr, "nudge_align")
    assert not lyr.nudge.aligning
    assert lyr.total_offset() == 150 and lyr.adjust_ms == 150
    assert prop(lyr, "nudgeToast") == "已對齊：微調 +150 ms"
    # 同一首重新開始（單曲重複、重播；播放器再送一次曲目）：微調保留（PV-480）
    lyr.on_track({"path": os.path.join(MUSIC, "song.wav"), "title": "Song"})
    qtbot.waitUntil(lambda: lyr.display is not None, timeout=5000)
    assert lyr.adjust_ms == 150
    # 記住這首：記在這首記住的設定；換曲歸零、回到這首時照記住的
    lyr.reg.action("lyrics.adjust.remember").trigger()
    assert lyr.song_record().get("nudge_ms") == 150
    click(qtbot, lyr, "nudge_plus")
    assert lyr.song_record().get("nudge_ms") == 200
    lyr.on_track({"path": os.path.join(MUSIC, "other.wav"), "title": "Other"})
    assert lyr.adjust_ms == 0 and not lyr.reg.action("lyrics.adjust.remember").isChecked()
    lyr.on_track({"path": os.path.join(MUSIC, "song.wav"), "title": "Song"})
    qtbot.waitUntil(lambda: lyr.display is not None, timeout=5000)
    assert lyr.adjust_ms == 200 and lyr.reg.action("lyrics.adjust.remember").isChecked()
    # 加到全域：全域偏移 +200、微調歸零、這首不再另外記
    lyr.reg.action("lyrics.adjust.toGlobal").trigger()
    assert lyr.conf("overlay.offset_ms") == 200
    assert lyr.adjust_ms == 0 and lyr.total_offset() == 200
    assert "nudge_ms" not in lyr.song_record()
    assert not lyr.reg.action("lyrics.adjust.remember").isChecked()
    assert not lyr.reg.action("lyrics.adjust.toGlobal").isEnabled()
    # 長間奏的正中間：附近沒有一句的開頭，不改
    lyr.on_state("pause", karastella.mono_ms())
    seek(qtbot, lyr, 11700)
    lyr.nudge.align_now()
    assert lyr.adjust_ms == 0
    assert prop(lyr, "nudgeToast").startswith("附近沒有句子的開頭")
    # 結束互動模式：那一組藏起來、準備中的對齊取消
    click(qtbot, lyr, "nudge_align")
    lyr.reg.action("lyrics.interactive.end").trigger()
    qtbot.waitUntil(lambda: not lyr.overlay.interactive, timeout=2000)
    assert not lyr.nudge.aligning
    assert not lyr.overlay.host.root.findChild(QQuickItem, "nudge").isVisible()
