"""桌面歌詞的樣式包（lyrics-ui §3.3、§3.6）：換樣式包（系統匣、設定畫面）、分層、熱重載、壞掉時保留上一個、
匯入、取代、刪除、換的時候問要不要保留覆寫、找不到時用內建預設但不改寫設定。工作目錄與來源都在 tmp_path；
訊息不送出（conftest 的 cross_app_messages）。"""

import pytest


def write_skin(folder, name, extra=""):
    folder.mkdir(parents=True, exist_ok=True)
    (folder / "skin.toml").write_text(
        f'[skin]\nformat = 1\nname = "{name}"\n[overlay]\nsweep_colors = {{ unsung = "#112233", sung = "#445566" }}\n'
        f"[overlay.fonts.main]\nsize = 60\nweight = 700\n{extra}",
        encoding="utf-8",
    )


@pytest.fixture
def env(qapp, tmp_path):
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings

    work = tmp_path / "work"
    work.mkdir()
    made = []

    def make():
        settings = Settings(tmp_path / "config")
        lyr = Lyrics(settings, None, None, tmp_path / "config", workdir=work, tray=False)
        made.append(lyr)
        return lyr

    yield make, work, tmp_path
    for lyr in made:
        dlg = getattr(lyr, "settings_dialog", None)
        if dlg is not None and dlg.isVisible():
            dlg.reject()
        lyr.close()


def test_default_is_ktv_classic_and_layers_apply(qtbot, env):
    make, work, _tmp = env
    write_skin(work / "skins" / "Blue", "Blue")
    lyr = make()
    assert lyr.skin.id == "builtin:ktv-classic"
    assert lyr.conf("overlay.sweep_colors") == {"unsung": "#ffffff", "sung": "#40b0ff"}
    lyr.set_skin("Blue")
    # 設定在背景排隊寫：讀檔之前先等寫完
    lyr.flush_settings()
    assert lyr.settings.load().get("overlay.skin") == "Blue"
    assert lyr.skin.id == "Blue" and lyr.conf("overlay.fonts")["main"] == {"size": 60, "weight": 700}
    host = lyr.overlay.host
    assert host._text == "#112233" and host._sung == "#445566"
    assert host.styles["main"]["weight"] == 700
    # 你的覆寫蓋在上面；只覆寫的那一格
    assert lyr.settings.save({"overlay.fonts.main": {"size": 30}}).ok
    lyr.apply_settings(["overlay.fonts"])
    assert lyr.conf("overlay.fonts")["main"] == {"size": 30, "weight": 700}
    # 樣式包不能設定的鍵：不受影響
    assert lyr.conf("overlay.offset_ms") == 0


def test_tray_menu_lists_skins_and_marks_broken_ones(qtbot, env):
    make, work, _tmp = env
    write_skin(work / "skins" / "Blue", "Blue")
    (work / "skins" / "Broken").mkdir(parents=True)
    (work / "skins" / "Broken" / "skin.toml").write_text("not toml [", encoding="utf-8")
    lyr = make()
    subs = {}
    from PySide6.QtWidgets import QMenu

    from karastella_lyrics import menus
    from karastella_lyrics.app import DYNAMIC_MENUS
    from karastella_qt.commands import fill_menu
    from karastella_qt.i18n import translate

    m = QMenu()
    fill_menu(m, menus.l1(translate), lyr.reg, dynamic=DYNAMIC_MENUS, menus=subs)
    lyr._fill_dynamic(subs)
    acts = subs["menu.lyrics.skin"].actions()
    # 內建 2＋你的 2，分隔線，最後是「管理…」（開樣式包頁）
    assert len(acts) == 6 and acts[4].isSeparator() and acts[5].objectName() == "lyrics.skin.manage"
    acts[5].trigger()
    assert lyr.settings_dialog.page_keys[lyr.settings_dialog.stack.currentIndex()] == "skins"
    lyr.settings_dialog.reject()
    acts = acts[:4]
    assert acts[0].isChecked() and not acts[1].isChecked()
    broken = [a for a in acts if not a.isEnabled()]
    assert len(broken) == 1
    acts[2].trigger()
    assert lyr.skin.id == "Blue"


def test_missing_skin_falls_back_without_rewriting_the_setting(qtbot, env):
    make, _work, _tmp = env
    lyr = make()
    assert lyr.settings.save({"overlay.skin": "Gone"}).ok
    lyr.apply_settings(["overlay.skin"])
    assert lyr.skin.id == "builtin:ktv-classic"
    assert lyr.settings.load().get("overlay.skin") == "Gone"


def test_hot_reload_applies_changes_and_keeps_the_last_good_one(qtbot, env):
    make, work, _tmp = env
    folder = work / "skins" / "Blue"
    write_skin(folder, "Blue")
    lyr = make()
    lyr.set_skin("Blue")
    assert lyr._skin_watch is not None and str(folder) in lyr._skin_watch.directories()
    write_skin(folder, "Blue", extra='outline = "#abcdef"\n')
    lyr.reload_skin()
    assert lyr.conf("overlay.fonts")["main"]["outline"] == "#abcdef"
    # 改壞了：保留上一個可用的
    (folder / "evil.qml").write_text("x", encoding="utf-8")
    lyr.reload_skin()
    assert lyr.skin.id == "Blue" and lyr.conf("overlay.fonts")["main"]["outline"] == "#abcdef"
    # 檔案改了會排一次重讀（等 500 ms 沒有新變化）
    lyr._skin_changed(str(folder))
    assert lyr._skin_reload.isActive()


def test_import_replace_and_delete_through_the_settings_page(qtbot, env, monkeypatch):
    make, work, tmp = env
    src = tmp / "source" / "Green Pack"
    write_skin(src, "Green")
    lyr = make()
    dlg = lyr.open_settings("skins")
    qtbot.addWidget(dlg)
    monkeypatch.setattr(dlg, "pick_skin_folder", lambda: str(src))
    from karastella_lyrics import settings_dialog as sd

    monkeypatch.setattr(sd.SkinImport, "exec", lambda self: (self.accept(), 1)[1])
    assert dlg._skin_import() == "Green Pack"
    assert (work / "skins" / "Green Pack" / "skin.toml").is_file()
    assert sorted(p.name for p in (work / "skins").iterdir()) == ["Green Pack"]
    assert [e.id for e in dlg.skin_entries][-1] == "Green Pack"
    # 同名：照「取代」
    write_skin(src, "Green 2")

    def replace(self):
        assert self.replace_button.isVisibleTo(self)
        self._replace()
        return 1

    monkeypatch.setattr(sd.SkinImport, "exec", replace)
    assert dlg._skin_import() == "Green Pack"
    assert "Green 2" in (work / "skins" / "Green Pack" / "skin.toml").read_text(encoding="utf-8")
    assert sorted(p.name for p in (work / "skins").iterdir()) == ["Green Pack"]
    # 被拒的：一個檔都不複製
    bad = tmp / "source" / "Bad"
    write_skin(bad, "Bad")
    (bad / "x.js").write_text("x", encoding="utf-8")
    monkeypatch.setattr(dlg, "pick_skin_folder", lambda: str(bad))
    monkeypatch.setattr(sd.SkinImport, "exec", lambda self: 0)
    assert dlg._skin_import() is None
    assert not (work / "skins" / "Bad").exists()
    # 刪除目前套用的：改用內建預設
    dlg.skin_list.setCurrentRow([e.id for e in dlg.skin_entries].index("Green Pack"))
    dlg._skin_apply()
    assert lyr.skin.id == "Green Pack"
    monkeypatch.setattr(dlg, "confirm", lambda _box, _yes: True)
    assert dlg._skin_delete()
    assert not (work / "skins" / "Green Pack").exists()
    assert lyr.skin.id == "builtin:ktv-classic"
    # 內建的不能刪
    dlg.skin_list.setCurrentRow(0)
    assert not dlg.skin_actions["delete"].isEnabled()


def test_switching_asks_once_about_overrides(qtbot, env, monkeypatch):
    make, work, _tmp = env
    write_skin(work / "skins" / "Blue", "Blue")
    lyr = make()
    assert lyr.settings.save({"overlay.fonts.main": {"size": 30}, "overlay.sweep_colors": {"sung": "#ff0000"}}).ok
    lyr.apply_settings(["overlay.fonts", "overlay.sweep_colors"])
    dlg = lyr.open_settings("skins")
    qtbot.addWidget(dlg)
    keys = [k for k, _t in dlg.overrides()]
    assert keys == ["overlay.sweep_colors.sung", "overlay.fonts.main.size"]
    asked = []
    monkeypatch.setattr(dlg, "ask_keep_overrides", lambda: asked.append(1) or "replace")
    dlg.skin_list.setCurrentRow([e.id for e in dlg.skin_entries].index("Blue"))
    dlg._skin_apply()
    dlg.accept()
    assert asked == [1]
    loaded = lyr.settings.load()
    assert loaded.get("overlay.skin") == "Blue"
    assert loaded.get("overlay.fonts.main") in (None, {})
    assert loaded.get("overlay.sweep_colors") in (None, {})
    assert lyr.conf("overlay.fonts")["main"] == {"size": 60, "weight": 700}


def test_every_skin_field_is_listed_and_labelled(qtbot, env):
    """樣式包頁的總覽列出每一欄（名稱、值、狀態），已覆寫的在前面；各頁的欄位旁標狀態、↺ 改回去（lyrics-ui §2、§3.3）。"""
    make, work, _tmp = env
    write_skin(work / "skins" / "Blue", "Blue")
    lyr = make()
    assert lyr.settings.save({"overlay.layout": {"margin": 10}, "overlay.align": "left"}).ok
    lyr.apply_settings(["overlay.layout", "overlay.align"])
    lyr.set_skin("Blue")
    dlg = lyr.open_settings("skins")
    qtbot.addWidget(dlg)
    rows = dlg.skin_fields()
    assert len(rows) > 50
    assert {k for k, *_x in rows[:2]} == {"overlay.align", "overlay.layout.margin"}
    assert [s for *_x, s in rows[:2]] == ["已覆寫", "已覆寫"]
    assert all(s != "已覆寫" for *_x, s in rows[2:])
    by = {k: (name, value, state) for k, name, value, state in rows}
    # 值是實際生效的（樣式包寫的 60 px）；名稱是畫面上的字，不是設定檔的鍵
    assert by["overlay.fonts.main.size"][1:] == ("60 px", "沿用樣式包")
    assert "fonts" not in by["overlay.fonts.main.size"][0] and "：" not in by["overlay.fonts.main.size"][0]
    # 同時歌詞沒設、主歌詞（樣式包）設了字重：跟著主歌詞
    assert by["overlay.fonts.simultaneous.weight"][2] == "跟隨主歌詞"
    assert dlg.override_list.topLevelItemCount() == len(rows)
    # 沒覆寫過的那一列不能改回；選已覆寫的可以
    dlg.override_list.setCurrentItem(dlg.override_list.topLevelItem(5))
    assert not dlg.override_actions["reset"].isEnabled()
    dlg.override_list.setCurrentItem(dlg.override_list.topLevelItem(0))
    assert dlg.override_actions["reset"].isEnabled()
    # 各頁的欄位旁：狀態與 ↺
    state, reset = dlg.states["overlay.layout.margin"]
    assert state.text() == "已覆寫" and reset.isEnabled()
    reset.click()
    assert state.text() == "沿用樣式包" and not reset.isEnabled()
    assert dlg.mine("overlay.layout.margin") is None
    dlg.widgets["overlay.sweep_easing"].setCurrentIndex(1)
    assert dlg.states["overlay.sweep_easing"][0].text() == "已覆寫"
    dlg.reject()


def test_role_labels_follow_the_skin(qtbot, env):
    make, work, _tmp = env
    write_skin(work / "skins" / "Blue", "Blue")
    lyr = make()
    lyr.set_skin("Blue")
    dlg = lyr.open_settings("fonts")
    qtbot.addWidget(dlg)
    dlg.role_box.setCurrentIndex(0)
    dlg._show_role()
    assert dlg.size_box.value() == 60
    assert dlg.size_state.text() == "沿用樣式包"
    dlg._set_role_field("size", 40)
    assert dlg.size_state.text() == "已覆寫"
    # 改一格不會把樣式包的其他欄位抄進你的覆寫
    assert lyr.user_conf("overlay.fonts.main", default=False) == {"size": 40}
    dlg._set_role_field("size", None)
    assert dlg.size_box.value() == 60
    dlg.reject()


def test_shadow_is_an_offset_copy_under_the_unsung_layer(qtbot, env):
    """陰影：只在未唱的底層下面一份位移的文字；外框與裁切框上下多留陰影的位移。"""
    from karastella_qt.render.host import find_item
    from karastella_qt.render.style import FONT_BASE

    make, work, _tmp = env
    write_skin(work / "skins" / "Shade", "Shade", extra='shadow = "#000000"\nshadow_alpha = 50\nshadow_dx = 4\nshadow_dy = 3\n')
    lyr = make()
    lyr.set_skin("Shade")
    from karastella_lyrics.settings_dialog import demo_scene

    lyr.presenter.set_demo(demo_scene())
    lyr.overlay.show()
    host = lyr.overlay.host
    qtbot.waitUntil(lambda: host.row(0) is not None and find_item(host.row(0), "shadow") is not None, timeout=3000)
    row = host.row(0)
    shadow = find_item(row, "shadow")
    assert shadow.property("visible")
    k = row.property("fontSize") / FONT_BASE
    # 陰影那一列是材質（hideSource），位移在貼上的那一份：sourceRect 往外留的邊＋陰影的位移（PV-417）
    copy = find_item(row, "shadowCopy")
    rect = copy.property("sourceRect")
    assert copy.property("x") == pytest.approx(rect.x() + 4 * k) and copy.property("y") == pytest.approx(rect.y() + 3 * k)
    assert row.property("shadowColor").alpha() == 128
    # 已唱那一份沒有陰影：陰影不在掃光的裁切框裡
    frame = find_item(row, "frame")
    assert find_item(frame, "shadow") is None
    # 沒有陰影的樣式包：不畫
    lyr.set_skin("builtin:ktv-classic")
    qtbot.waitUntil(lambda: host.row(0) is not None and not host.row(0).property("shadowed"), timeout=3000)
    lyr.presenter.set_demo(None)


def test_align_and_easing_come_from_the_skin_and_the_display_page(qtbot, env):
    """對齊與掃光方式：樣式包設的照用；設定「顯示」頁的欄位顯示目前的值，改了即時套用；換樣式包時跟著換。"""
    make, work, _tmp = env
    folder = work / "skins" / "Right"
    folder.mkdir(parents=True)
    (folder / "skin.toml").write_text('[skin]\nformat = 1\nname = "Right"\n[overlay]\nalign = "right"\nsweep_easing = "ease"\n', encoding="utf-8")
    lyr = make()
    root = lyr.overlay.host.root
    assert root.property("align") == "center" and root.property("sweepEasing") == "linear"
    lyr.set_skin("Right")
    assert root.property("align") == "right" and root.property("sweepEasing") == "ease"
    dlg = lyr.open_settings("display")
    qtbot.addWidget(dlg)
    box = dlg.widgets["overlay.align"]
    assert box.currentData() == "right"
    box.setCurrentIndex(box.findData("left"))
    assert root.property("align") == "left"
    # 換回內建：你改的「靠左」留著（是你的覆寫）、掃光照內建的等速
    dlg.show_page("skins")
    dlg.skin_list.setCurrentRow(0)
    dlg._skin_apply()
    assert root.property("align") == "left" and root.property("sweepEasing") == "linear"
    assert dlg.widgets["overlay.sweep_easing"].currentData() == "linear"
    dlg.reject()
    assert root.property("align") == "right"


def test_backing_and_emphasis_styles_come_from_the_skin_and_the_display_page(qtbot, env):
    """標成伴唱、強調的字（PV-570）：樣式包能設定、設定「顯示」頁能改，改了即時套用；沒設時淡化與底線。"""
    make, work, _tmp = env
    folder = work / "skins" / "Marks"
    folder.mkdir(parents=True)
    (folder / "skin.toml").write_text(
        '[skin]\nformat = 1\nname = "Marks"\n[overlay]\npart_style = "dim_small"\nemphasis_style = "large"\n', encoding="utf-8")
    lyr = make()
    root = lyr.overlay.host.root
    look = lambda: (root.property("partFade") < 1, root.property("partScale") < 1, root.property("emphasisScale") > 1, root.property("emphasisLine"))
    assert look() == (True, False, False, True)
    lyr.set_skin("Marks")
    assert look() == (True, True, True, False)
    dlg = lyr.open_settings("display")
    qtbot.addWidget(dlg)
    part, mark = dlg.widgets["overlay.part_style"], dlg.widgets["overlay.emphasis_style"]
    assert (part.currentData(), mark.currentData()) == ("dim_small", "large")
    part.setCurrentIndex(part.findData("plain"))
    mark.setCurrentIndex(mark.findData("line"))
    assert look() == (False, False, False, True)
    # 樣式包頁的「你的覆寫」列得出這兩項
    assert {k for k, _v in dlg.overrides()} >= {"overlay.part_style", "overlay.emphasis_style"}
    dlg.reject()
    assert look() == (True, True, True, False)
    # 高對比：不淡化，大小照舊
    assert lyr.settings.save({"overlay.high_contrast": "on"}).ok
    lyr.apply_settings(["overlay.high_contrast"])
    assert look() == (False, True, True, False)


def test_line_flow_from_the_skin_and_the_display_page(qtbot, env):
    """換句方式：樣式包能設定、設定「顯示」頁能改；顯示行數只在設定裡；核心照它排。"""
    import json

    import karastella
    from karastella_qt.render.style import line_flow

    make, work, tmp = env
    folder = work / "skins" / "Slots"
    folder.mkdir(parents=True)
    (folder / "skin.toml").write_text('[skin]\nformat = 1\nname = "Slots"\n[overlay]\nline_flow = "slots"\n', encoding="utf-8")
    lyr = make()
    assert line_flow(lyr.conf) == {"flow": "scroll", "lines": 2}
    lyr.set_skin("Slots")
    assert line_flow(lyr.conf) == {"flow": "slots", "lines": 2}
    dlg = lyr.open_settings("display")
    qtbot.addWidget(dlg)
    assert dlg.widgets["overlay.line_flow"].currentData() == "slots"
    dlg.widgets["overlay.lines_shown"].setValue(3)
    assert line_flow(lyr.conf) == {"flow": "slots", "lines": 3}
    dlg.reject()
    # 核心：A 唱完那一格換成 C、B 不動（合成的字母，不是歌詞）
    lrc = tmp / "s.lrc"
    lrc.write_text("[00:01.00]A\n[00:02.00]B\n[00:03.00]C\n", encoding="utf-8")
    s = karastella.Session.open(str(lrc))

    def texts(flow, t):
        d = s.display(reading="none", flow=flow, lines=2)
        sc = json.loads(d.scene_at(t)[0])
        return ["".join(r["text"] for u in row["units"] for r in u["runs"]) for row in sc["rows"]]

    assert texts("slots", 2500) == ["C", "B"]
    assert texts("scroll", 2500) == ["B", "C"]


def test_menu_uses_the_cached_skin_list(qtbot, env, monkeypatch):
    """右鍵選單打開時不掃磁碟：清單用快取；skins/ 有變動、設定畫面要新的時才重掃。"""
    make, work, _tmp = env
    write_skin(work / "skins" / "Blue", "Blue")
    lyr = make()
    from karastella_qt import skinpack

    calls = []
    real = skinpack.scan
    monkeypatch.setattr(skinpack, "scan", lambda *a, **k: (calls.append(1), real(*a, **k))[1])
    first = lyr.skin_list()
    again = lyr.skin_list()
    assert again is first and len(calls) <= 1
    # skins/ 有變動（新的樣式包）：下一次重掃，看得到新的
    write_skin(work / "skins" / "Red", "Red")
    lyr._skin_changed()
    names = [e.id for e in lyr.skin_list()]
    assert "Red" in names and len(calls) == 2
    # 設定畫面要新的
    lyr.skin_list(fresh=True)
    assert len(calls) == 3
