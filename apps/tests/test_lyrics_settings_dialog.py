"""桌面歌詞設定（design/lyrics-ui §1、§3；PV-86）：改了立即套用、確定才寫檔、取消還原；示範文字；字型表的操作；
每頁的助記符不重複。桌面歌詞在測試行程裡跑（不開播放器的管道、沒有系統匣）。"""

import re

import pytest


@pytest.fixture
def lyr(qapp, tmp_path):
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings

    settings = Settings(tmp_path / "config")
    lyr = Lyrics(settings, None, None, tmp_path / "config", workdir=None, tray=False)
    yield lyr
    dlg = getattr(lyr, "settings_dialog", None)
    if dlg is not None and dlg.isVisible():
        dlg.reject()
    lyr.close()


def stored(lyr, key):
    return lyr.settings.load().get(key)


def test_demo_text_while_open_and_gone_after(qtbot, lyr):
    dlg = lyr.open_settings()
    qtbot.addWidget(dlg)
    assert lyr.presenter.demo is not None
    assert lyr.overlay.visible
    row = lyr.overlay.host.row(0)
    assert row is not None and "".join(u["text"] for u in row.property("units")).startswith("言")
    dlg.reject()
    assert lyr.presenter.demo is None
    assert lyr.overlay.host.row(0) is None


def test_changes_apply_at_once_and_ok_writes_them(qtbot, lyr):
    dlg = lyr.open_settings()
    qtbot.addWidget(dlg)
    dlg.show_page("fonts")
    dlg.role_box.setCurrentIndex(0)
    dlg.size_box.setValue(60)
    # 立即套用到畫面（只在記憶體）
    assert lyr.overlay.host.styles["main"]["px"] == pytest.approx(60)
    assert stored(lyr, "overlay.fonts.main") is None
    assert dlg.size_state.text() != "" and dlg.size_reset.isEnabled()
    dlg.widgets["overlay.offset_ms"].setValue(120)
    assert lyr.total_offset() == 120
    dlg.accept()
    assert stored(lyr, "overlay.fonts.main") == {"size": 60.0}
    assert stored(lyr, "overlay.offset_ms") == 120
    assert lyr.pending == {}
    assert lyr.overlay.host.styles["main"]["px"] == pytest.approx(60)


def test_cancel_restores_everything_including_tray_changes(qtbot, lyr):
    assert lyr.settings.save({"overlay.font_scale": 110}).ok
    dlg = lyr.open_settings()
    qtbot.addWidget(dlg)
    dlg.widgets["overlay.intro_countdown_ms"].setValue(9)
    assert lyr._countdown_ms() == 9000
    # 開著時從系統匣改了字級
    lyr.set_scale(150)
    # 設定在背景排隊寫：讀檔之前先等寫完
    lyr.flush_settings()
    assert stored(lyr, "overlay.font_scale") == 150
    dlg.reject()
    assert lyr._countdown_ms() == 5000
    assert stored(lyr, "overlay.intro_countdown_ms") is None
    assert stored(lyr, "overlay.font_scale") == 110
    assert lyr._scale() == 110


def test_simultaneous_shows_what_it_follows(qtbot, lyr):
    assert lyr.settings.save({"overlay.fonts.main": {"weight": 700}}).ok
    dlg = lyr.open_settings()
    qtbot.addWidget(dlg)
    dlg.role_box.setCurrentIndex(dlg.role_box.findData("simultaneous"))
    assert dlg.weight_box.currentData() == 700
    assert dlg.weight_state.text() == "跟隨主歌詞"
    assert dlg.size_state.text() == "沿用樣式包"
    assert not dlg.weight_reset.isEnabled()
    # 改回樣式包
    dlg.role_box.setCurrentIndex(0)
    assert dlg.weight_reset.isEnabled()
    dlg.weight_reset.click()
    assert lyr.user_conf("overlay.fonts.main", default=False) is None
    # 沒設＝預設字重（PV-413）；測試環境沒有字型包，字型風格是系統字型（PV-415）
    from karastella_qt.render.style import default_weights

    assert dlg.weight_box.currentData() == default_weights("system")[0]


def test_singer_plate_role_has_only_size_and_weight(qtbot, lyr):
    """「演唱者名牌」角色（PV-174）：調大小、字重（預設 700）與陰影（PV-362）；顏色、外框、字距那幾列整列藏起來，換回別的角色再出現。"""
    dlg = lyr.open_settings()
    qtbot.addWidget(dlg)
    dlg.show_page("fonts")
    form = dlg._role_form
    rows = [dlg.color_button, dlg.spacing_box]
    dlg.role_box.setCurrentIndex(dlg.role_box.findData("singer"))
    from karastella_qt.render.style import default_weights

    # 名牌沒設＝預設字重（PV-413）；測試環境沒有字型包＝系統字型（PV-415）
    assert dlg.weight_box.currentData() == default_weights("system")[2]
    assert not any(form.isRowVisible(w.parentWidget()) for w in rows)
    assert form.isRowVisible(dlg.shadow_on.parentWidget())
    # 名牌的外框＝名牌的邊框（預設 1.5 px）
    assert form.isRowVisible(dlg.outline_on.parentWidget()) and dlg.outline_width_box.value() == 1.5
    dlg.size_box.setValue(30)
    assert lyr.overlay.host.styles["singer"]["px"] == pytest.approx(30)
    dlg.role_box.setCurrentIndex(0)
    assert all(form.isRowVisible(w.parentWidget()) for w in rows)
    dlg.accept()
    assert stored(lyr, "overlay.fonts.singer") == {"size": 30.0}



def test_singer_plate_ruby_size(qtbot, lyr):
    """「演唱者名牌」的「讀音大小」：只有名牌角色有這一列；預設標準 0.55；
    選了就存（不顯示存 0）、即時套用；改回樣式包拿掉。"""
    dlg = lyr.open_settings()
    qtbot.addWidget(dlg)
    dlg.show_page("fonts")
    form = dlg._role_form
    box = dlg.plate_ruby_box
    assert not form.isRowVisible(box.parentWidget())
    dlg.role_box.setCurrentIndex(dlg.role_box.findData("singer"))
    assert form.isRowVisible(box.parentWidget())
    assert box.currentData() == pytest.approx(0.55)
    box.setCurrentIndex(box.findData(0.7))
    assert lyr.overlay.host.styles["singer"]["ruby_scale"] == pytest.approx(0.7)
    box.setCurrentIndex(box.findData(0.0))
    assert lyr.overlay.host.styles["singer"]["ruby_scale"] == 0
    assert dlg.plate_ruby_reset.isEnabled()
    dlg.accept()
    assert stored(lyr, "overlay.fonts.singer") == {"ruby_scale": 0}
    dlg = lyr.open_settings()
    qtbot.addWidget(dlg)
    dlg.show_page("fonts")
    dlg.role_box.setCurrentIndex(dlg.role_box.findData("singer"))
    assert dlg.plate_ruby_box.currentData() == 0
    dlg.plate_ruby_reset.click()
    assert dlg.plate_ruby_box.currentData() == pytest.approx(0.55)
    dlg.accept()
    assert stored(lyr, "overlay.fonts.singer") is None


def test_script_font_table_operations(qtbot, lyr):
    dlg = lyr.open_settings()
    qtbot.addWidget(dlg)
    tree = dlg.font_tree
    ja = tree.topLevelItem(0)
    tree.setCurrentItem(ja.child(0))
    a = dlg.font_actions
    assert a["change"].isEnabled() and not a["up"].isEnabled() and a["down"].isEnabled()
    a["down"].trigger()
    m = lyr.conf("overlay.script_font_map")
    assert m["ja"][:2] == ["Yu Gothic UI", "Noto Sans JP"]
    a["remove"].trigger()
    assert "Noto Sans JP" not in lyr.conf("overlay.script_font_map")["ja"]
    assert tree.topLevelItem(0).text(0) == "日文（已覆寫）"
    # 右鍵選單（L4）：和按鈕同一組動作
    menu = dlg._font_menu(tree.visualItemRect(tree.currentItem()).center())
    assert [x.objectName() for x in menu.actions() if not x.isSeparator()] == ["fonts.change", "fonts.add", "fonts.remove", "fonts.up", "fonts.down", "fonts.reset"]
    menu.close()
    a["reset"].trigger()
    assert "ja" not in (lyr.conf("overlay.script_font_map") or {})
    # 畫面上的字型表也跟著換（桌面歌詞即時套用）
    assert lyr.fonts.families("ja") == FONT_JA(lyr)
    dlg.accept()
    assert stored(lyr, "overlay.script_font_map") is None


def FONT_JA(lyr):  # noqa: N802
    from karastella_qt.render.fonts import DEFAULT_MAP

    return [f for f in DEFAULT_MAP["ja"] if f in lyr.fonts.installed]


def test_clear_records(qtbot, lyr):
    lyr.settings.remember("audio", {"path": "x"}, {"cjk": "ja"})
    dlg = lyr.open_settings()
    qtbot.addWidget(dlg)
    assert dlg.clear_records("audio", confirm=False)
    assert lyr.settings.record("audio", {"path": "x"}) is None


def test_mnemonics_are_unique_on_each_page(qtbot, lyr):
    from PySide6.QtWidgets import QAbstractButton, QLabel

    dlg = lyr.open_settings()
    qtbot.addWidget(dlg)
    for i in range(dlg.stack.count()):
        page = dlg.stack.widget(i)
        letters = []
        for w in page.findChildren(QLabel) + page.findChildren(QAbstractButton):
            m = re.search(r"&(\w)", w.text().replace("&&", ""))
            if m:
                letters.append(m.group(1).upper())
        assert len(letters) == len(set(letters)), (page.objectName(), letters)


def test_discovery_order_and_folders(qtbot, lyr, tmp_path, monkeypatch):
    from PySide6.QtCore import Qt

    dlg = lyr.open_settings()
    qtbot.addWidget(dlg)
    researched = []
    monkeypatch.setattr(lyr.finder, "research", lambda: researched.append(1))
    layers = dlg.layers
    # 取消勾選「內嵌歌詞」、把「歌詞資料夾」移到最前
    layers.item(3).setCheckState(Qt.CheckState.Unchecked)
    assert lyr.conf("discovery.order") == ["workdir", "sidecar", "folder"]
    assert lyr.finder.order() == ["workdir", "sidecar", "folder"]
    layers.setCurrentRow(2)
    dlg._move_layer(-1)
    dlg._move_layer(-1)
    assert lyr.conf("discovery.order") == ["folder", "workdir", "sidecar"]
    assert researched
    # 歌詞資料夾：新增（換掉選資料夾的對話框）、含子資料夾、重複的不加、移除
    folder = str(tmp_path / "lyrics")
    monkeypatch.setattr(dlg, "pick_folder", lambda: folder)
    dlg.folder_actions["add"].trigger()
    dlg.folder_actions["add"].trigger()
    assert lyr.conf("discovery.lyric_folders") == [{"path": folder, "recursive": False}]
    dlg.folder_actions["recursive"].trigger()
    assert lyr.finder.folders() == [(folder, True)]
    menu = dlg._folder_menu(dlg.folders.visualItemRect(dlg.folders.currentItem()).center())
    assert [a.objectName() for a in menu.actions() if not a.isSeparator()] == ["folders.add", "folders.remove", "folders.up", "folders.down", "folders.recursive", "folders.open"]
    menu.close()
    dlg.accept()
    assert stored(lyr, "discovery.order") == ["folder", "workdir", "sidecar"]
    assert stored(lyr, "discovery.lyric_folders") == [{"path": folder, "recursive": True}]
    dlg2 = lyr.open_settings()
    qtbot.addWidget(dlg2)
    dlg2.folders.setCurrentItem(dlg2.folders.topLevelItem(0))
    dlg2.folder_actions["remove"].trigger()
    dlg2.reject()
    assert stored(lyr, "discovery.lyric_folders") == [{"path": folder, "recursive": True}]


def test_players_page(qtbot, lyr):
    lyr.source.list = [{"conn": 1, "player": "fb2k", "number": 1, "player_version": "2.26", "adapter_version": "0.1.0"}]
    lyr.source.active_conn = 1
    lyr.on_adapter_log("fb2k", "error", "x.failed", "something failed")
    dlg = lyr.open_settings()
    qtbot.addWidget(dlg)
    assert dlg.player_tree.topLevelItem(0).text(0) == "⁨foobar2000⁩"
    assert dlg.player_tree.topLevelItem(0).text(1) == "已連線（目前的來源）"
    assert dlg.errors.topLevelItemCount() == 1 and dlg.errors.topLevelItem(0).text(2) == "x.failed"
    # 來源：指定 fb2k
    dlg.source_box.setCurrentIndex(dlg.source_box.findData("fb2k"))
    assert lyr.conf("overlay.source") == "fb2k"
    # 偏移：內建 +55（VLC 每個平台都有內建值），改成 +20；改回 +55＝拿掉你設的
    dlg.offset_player.setCurrentIndex(dlg.offset_player.findData("vlc"))
    assert dlg.offset_box.value() == 55
    lyr.player = "vlc"
    dlg.offset_box.setValue(20)
    assert lyr.total_offset() == 20
    dlg.accept()
    assert stored(lyr, "overlay.player_offsets.vlc") == 20
    assert stored(lyr, "overlay.source") == "fb2k"
    dlg2 = lyr.open_settings()
    qtbot.addWidget(dlg2)
    dlg2.offset_player.setCurrentIndex(dlg2.offset_player.findData("vlc"))
    dlg2.offset_box.setValue(55)
    dlg2.accept()
    assert stored(lyr, "overlay.player_offsets.vlc") is None


def _inside(dlg):
    from PySide6.QtGui import QGuiApplication

    frame = dlg.frameGeometry()
    screen = QGuiApplication.screenAt(frame.center()) or dlg.screen()
    avail = screen.availableGeometry()
    return avail.contains(frame.topLeft()) and avail.contains(frame.bottomRight()), frame, avail


def test_the_title_bar_is_always_on_screen(qtbot, lyr):
    """一開就整個（含標題列）在螢幕的可用範圍裡：之前字型頁太高，對話框的最小高度比螢幕高，標題列在上緣外面
    拖不動。每頁可以捲，最小高度不跟著最高的那一頁。"""
    from PySide6.QtWidgets import QScrollArea

    dlg = lyr.open_settings()
    qtbot.addWidget(dlg)
    qtbot.waitUntil(lambda: _inside(dlg)[0], timeout=3000)
    for i in range(dlg.stack.count()):
        page = dlg.stack.widget(i)
        assert isinstance(page, QScrollArea) and page.widgetResizable()
    avail = _inside(dlg)[2]
    assert dlg.minimumSizeHint().height() < avail.height() * 0.6
    # 記錯的位置（上緣外面、比螢幕大）：照樣拉回螢幕裡
    dlg.resize(avail.width() + 400, avail.height() + 400)
    dlg.move(avail.left() - 200, avail.top() - 300)
    from karastella_qt import winpos

    winpos.fit(dlg)
    qtbot.waitUntil(lambda: _inside(dlg)[0], timeout=3000)


def test_it_reopens_where_you_left_it(qtbot, lyr):
    """關掉時記下位置與大小（介面狀態 state/ui.json，依螢幕名稱），重開在同一個地方（settings §9.2）。"""
    dlg = lyr.open_settings()
    qtbot.addWidget(dlg)
    qtbot.waitUntil(lambda: _inside(dlg)[0], timeout=3000)
    avail = _inside(dlg)[2]
    dlg.resize(700, 480)
    dlg.move(avail.left() + 40, avail.top() + 30)
    qtbot.waitUntil(lambda: dlg.frameGeometry().topLeft().x() == avail.left() + 40, timeout=3000)
    want = (dlg.geometry().topLeft(), dlg.size())
    dlg.reject()
    state, _kept, _diags = lyr.settings.ui_state()
    saved = state["windows"]["lyrics.settings"]
    assert (saved["x"], saved["y"], saved["w"], saved["h"]) == (want[0].x(), want[0].y(), 700, 480)
    dlg2 = lyr.open_settings()
    qtbot.addWidget(dlg2)
    assert dlg2 is not dlg
    qtbot.waitUntil(lambda: dlg2.geometry().topLeft() == want[0], timeout=3000)
    assert dlg2.size() == want[1]
    # 記的那個螢幕不在了：不照記的放（交給系統），照樣在螢幕裡
    dlg2.reject()
    state, _kept, _diags = lyr.settings.ui_state()
    state["windows"]["lyrics.settings"]["screen"] = "不存在的螢幕"
    assert lyr.settings.save_ui_state(state).ok
    dlg3 = lyr.open_settings()
    qtbot.addWidget(dlg3)
    assert dlg3._placed is False
    qtbot.waitUntil(lambda: _inside(dlg3)[0], timeout=3000)


def test_singer_colors_in_the_dialog(qtbot, lyr, monkeypatch):
    """合唱色與「名字 → 顏色」表在設定畫面裡改（singer-display §6；PV-352）：確定才寫、取消還原、移除會拿掉。"""
    dlg = lyr.open_settings()
    qtbot.addWidget(dlg)
    dlg.show_page("fonts")
    assert dlg.chorus_button.text() == "#ffc20e" and not dlg.chorus_reset.isEnabled()
    picks = iter(["#123456", "#00aa00", "#aa0000", "#0000aa"])
    monkeypatch.setattr(dlg, "_ask_color", lambda current: next(picks))
    names = iter(["甲", "乙"])
    monkeypatch.setattr(dlg, "_ask_singer_name", lambda: next(names))
    dlg.chorus_button.click()
    assert dlg.chorus_button.text() == "#123456" and dlg.chorus_reset.isEnabled()
    assert lyr.conf("overlay.singer_chorus_color") == "#123456"
    dlg.singer_actions["add"].trigger()
    dlg.singer_actions["add"].trigger()
    assert lyr.conf("overlay.singer_colors") == {"甲": "#00aa00", "乙": "#aa0000"}
    # 選到「乙」才能變更、移除
    assert dlg.singer_list.currentItem().text(0) == "乙" and dlg.singer_actions["remove"].isEnabled()
    dlg.singer_actions["color"].trigger()
    assert lyr.conf("overlay.singer_colors")["乙"] == "#0000aa"
    # 右鍵選單和按鈕是同一組動作
    menu = dlg._singer_menu(dlg.singer_list.rect().center())
    assert dlg.singer_actions["remove"] in menu.actions()
    menu.close()
    # 還沒按確定：檔裡沒有
    assert stored(lyr, "overlay.singer_colors") is None
    dlg.accept()
    assert stored(lyr, "overlay.singer_chorus_color") == "#123456"
    assert stored(lyr, "overlay.singer_colors") == {"甲": "#00aa00", "乙": "#0000aa"}
    # 再開：移除「甲」、合唱色重設，按取消 → 不變
    dlg2 = lyr.open_settings()
    qtbot.addWidget(dlg2)
    dlg2.show_page("fonts")
    items = [dlg2.singer_list.topLevelItem(i) for i in range(dlg2.singer_list.topLevelItemCount())]
    dlg2.singer_list.setCurrentItem(next(it for it in items if it.text(0) == "甲"))
    dlg2.singer_actions["remove"].trigger()
    dlg2.chorus_reset.click()
    assert lyr.conf("overlay.singer_colors") == {"乙": "#0000aa"}
    dlg2.reject()
    assert lyr.conf("overlay.singer_colors") == {"甲": "#00aa00", "乙": "#0000aa"}
    assert lyr.conf("overlay.singer_chorus_color") == "#123456"
    # 確定的話移除真的寫進檔
    dlg3 = lyr.open_settings()
    qtbot.addWidget(dlg3)
    dlg3.show_page("fonts")
    items = [dlg3.singer_list.topLevelItem(i) for i in range(dlg3.singer_list.topLevelItemCount())]
    dlg3.singer_list.setCurrentItem(next(it for it in items if it.text(0) == "甲"))
    dlg3.singer_actions["remove"].trigger()
    dlg3.accept()
    assert stored(lyr, "overlay.singer_colors") == {"乙": "#0000aa"}


def test_outline_width_per_role_and_reset_with_the_outline(qtbot, lyr):
    """外框粗細（預設 PV-439）：主歌詞預設 1.5 px；改了寫 outline_width（0.5 一格）、標「已覆寫」；
    外框那一列的還原把外框色與粗細一起拿掉；0＝沒有外框。"""
    dlg = lyr.open_settings()
    qtbot.addWidget(dlg)
    dlg.show_page("fonts")
    dlg.role_box.setCurrentIndex(dlg.role_box.findData("main"))
    assert dlg.outline_width_box.value() == 1.5
    dlg.outline_width_box.setValue(4.5)
    assert dlg.value("overlay.fonts.main")["outline_width"] == 4.5
    assert dlg.outline_state.text() == "已覆寫" and dlg.outline_reset.isEnabled()
    dlg.outline_reset.click()
    assert "outline_width" not in (dlg.value("overlay.fonts.main") or {})
    assert dlg.outline_width_box.value() == 1.5
    dlg.outline_width_box.setValue(0)
    assert dlg.outline_width_box.text() == "0 px（沒有外框）"


def test_hint_when_the_song_marks_no_singers(qtbot, lyr):
    """目前這首的歌詞沒標演唱者時，演唱者那一組多一句提示（不拿曲目的演唱者來猜）；有標或沒有歌詞時不寫。"""
    from PySide6.QtWidgets import QLabel

    hint = "此歌曲的歌詞未標示演唱者，因此不會顯示名牌與演唱者的顏色（不會以曲目的演唱者推測）。"

    class Shown:
        def __init__(self, marked):
            self.singers_marked = marked

    def labels(dlg):
        return [w.text() for w in dlg.findChildren(QLabel)]

    for display, want in ((Shown(False), True), (Shown(True), False), (None, False)):
        lyr.presenter.display = display
        dlg = lyr.open_settings()
        qtbot.addWidget(dlg)
        assert (hint in labels(dlg)) is want, display
        dlg.reject()
    lyr.presenter.display = None
