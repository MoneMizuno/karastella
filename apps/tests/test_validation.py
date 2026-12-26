"""驗證面板（studio-ui §1.3、§1.6、S14）。"""

import karastella
from karastella_qt.workdir import Workdir
from karastella_studio import validation
from karastella_studio.app import build_main_window

# 合成的兩行（不是歌詞）：第 1 行第 2 個單位比第 1 個早
BACKWARD = b"[00:01.00]<00:01.00>a<00:00.50>b\n[00:03.00]<00:03.00>c\n"


def lrc(tmp_path, data=BACKWARD):
    p = tmp_path / "x.lrc"
    p.write_bytes(data)
    return p


def test_binding_lists_checks_with_places(tmp_path):
    s = karastella.Session.open(str(lrc(tmp_path)))
    got = [t for t in s.validate() if t[2] == "time.non_monotonic"]
    assert len(got) == 1
    source, severity, _code, args, message, place = got[0]
    assert (source, severity) == ("check", "warning") and message
    assert (place["number"], place["word"], place["row"], place["label"]) == (1, 1, 0, None)
    assert "time" in args and "prev" in args
    # 改好：沒有了
    s.select(place_track(s), place_line(s), 1)
    s.set_time(1500)
    assert all(t[2] != "time.non_monotonic" for t in s.validate())


def place_track(s):
    return s.rows(0, 1)[0][1]


def place_line(s):
    return s.rows(0, 1)[0][2]


def test_place_texts():
    base = {"label": None, "track": True, "number": None, "word": None, "row": None, "reading": None, "segment": None, "tag": None, "src_line": None, "src_col": None}
    assert validation.place_text(None) == ""
    assert validation.place_text({**base, "number": 4, "word": 1}) == "第 4 行第 2 個"
    assert validation.place_text({**base, "number": 4, "word": 1, "reading": 0}) == "第 4 行第 2 個的讀音"
    assert validation.place_text({**base, "number": 4, "word": 1, "reading": 1, "segment": 2}) == "第 4 行第 2 個的第 2 份讀音第 3 段"
    assert validation.place_text({**base, "number": 2, "label": ("simultaneous", None, 1, 0)}) == "〈同時歌詞 1〉 #2"
    assert validation.place_text({**base, "tag": 0}) == "檔頭標籤第 1 個"
    # 行不在了：改寫原檔位置
    assert validation.place_text({**base, "src_line": 7}) == "原檔第 7 行"
    assert validation.place_text({**base, "src_line": 7, "src_col": 3}) == "原檔第 7 行第 3 字"
    assert validation.place_text({**base, "label": ("translation", "中文", 1, 0)}) == "〈中文〉"
    assert validation.place_text({**base}) == "〈主歌詞〉"


def studio(qtbot, tmp_path):
    win = build_main_window()
    qtbot.addWidget(win)
    win.workdir = Workdir(tmp_path, "ok")
    return win


def rows(v):
    t = v.tree
    return [[t.topLevelItem(i).text(c) for c in range(3)] for i in range(t.topLevelItemCount())]


def test_panel_lists_jumps_and_follows_edits(qtbot, tmp_path, language):
    language("zh-Hant-TW")
    win = studio(qtbot, tmp_path)
    v = win.validation
    assert rows(v) == [["", "", "沒有問題"]] and v.counts.text() == "錯 0／警 0"
    win.document.open_path(lrc(tmp_path))
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    got = [r for r in rows(v) if r[1] == "第 1 行第 2 個"]
    assert got and got[0][0] == "警告" and got[0][2] and got[0][2] != "time.non_monotonic"
    assert v.counts.text().startswith("錯 0／警 ")
    # 跳至：選到那一站
    item = next(v.tree.topLevelItem(i) for i in range(v.tree.topLevelItemCount()) if v.tree.topLevelItem(i).text(1) == "第 1 行第 2 個")
    v.tree.setCurrentItem(item)
    win.commands.action("tools.validate.goto").trigger()
    s = win.document.session
    assert s.selection[1:] == (place_line(s), 1)
    # 改好之後過一下就重跑
    win.editing.run(lambda s: s.set_time(1500))
    qtbot.waitUntil(lambda: all(r[1] != "第 1 行第 2 個" for r in rows(v)), timeout=3000)


def test_filters_steps_menu_and_tapping(qtbot, tmp_path):
    win = studio(qtbot, tmp_path)
    v = win.validation
    win.document.open_path(lrc(tmp_path))
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    n = len([e for e in v.entries if e.severity == "warning"])
    assert n >= 1
    win.commands.action("tools.validate.filter.warning").setChecked(False)
    assert all(r[0] != "警告" for r in rows(v))
    win.commands.action("tools.validate.filter.warning").setChecked(True)
    # 下一個：從頭開始、到底繞回
    v.tree.setCurrentItem(None)
    win.commands.action("tools.validate.next").trigger()
    first = v.current()
    for _ in range(v.tree.topLevelItemCount()):
        win.commands.action("tools.validate.next").trigger()
    assert v.current() is first
    menu = v.build_context_menu()
    texts = [a.text() for a in menu.actions() if not a.isSeparator()]
    assert "跳至目前問題(&G)" in texts and "複製(&C)" in texts and "篩選(&F)" in texts
    # 打點中不重跑，離開打點中才跑
    win.tapping.state = "live"
    v.refresh()
    assert v._pending
    win.tapping.state = "off"
    win.tapping.settled.emit()
    assert not v._pending


def test_panel_toggle_and_status_button(qtbot, tmp_path):
    win = studio(qtbot, tmp_path)
    win.show()
    action = win.commands.action("view.panel.validation")
    assert action.isChecked() and win.validation.dock.isVisible()
    action.setChecked(False)
    assert not win.validation.dock.isVisible()
    win.validation.counts.click()
    assert win.validation.dock.isVisible() and action.isChecked()


def test_each_code_is_capped_and_truncation_is_listed(tmp_path):
    # 每個單位都倒退的合成假名：time.non_monotonic 很多條
    lines, t = [], 600_000
    for _ in range(60):
        tags = "".join(f"<{(t - k * 100) // 60000:02d}:{(t - k * 100) // 1000 % 60:02d}.{(t - k * 100) % 1000 // 10:02d}>あ" for k in range(5))
        lines.append(f"[{t // 60000:02d}:{t // 1000 % 60:02d}.00]" + tags)
        t -= 1000
    s = karastella.Session.open(str(lrc(tmp_path, ("\n".join(lines) + "\n").encode())))
    got = s.validate(per_code=10)
    codes = [t[2] for t in got if t[0] == "check"]
    assert codes.count("time.non_monotonic") == 10
    truncated = [t for t in got if t[2] == "diag.truncated"]
    assert truncated and truncated[-1] == got[-1]
    assert '"dropped"' in truncated[0][3] and "time.non_monotonic" in truncated[0][3]


def test_goto_selects_the_reading_part(qtbot, tmp_path, language):
    """位置指到讀音的某一段（核心給 `kana`＝照全假名打點的站序）時，跳至選到那一段。"""
    from PySide6.QtCore import Qt
    from PySide6.QtWidgets import QTreeWidgetItem

    language("zh-Hant-TW")
    win = studio(qtbot, tmp_path)
    v = win.validation
    win.document.open_path(lrc(tmp_path))
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    s = win.document.session
    assert len(s.kana_stations(place_track(s), place_line(s))[0]) >= 2
    place = {"label": None, "track": True, "number": 1, "word": 1, "row": 0, "track_id": place_track(s), "line_id": place_line(s),
             "reading": 0, "segment": 0, "kana": 1, "tag": None, "src_line": None, "src_col": None}
    item = QTreeWidgetItem(["", "", "x"])
    item.setData(0, Qt.ItemDataRole.UserRole, validation.Entry("check", "warning", "x", "{}", "x", place))
    v.tree.addTopLevelItem(item)
    v.tree.setCurrentItem(item)
    v.goto()
    assert s.selection[2] == ("kana", 1)
    # 沒有 kana：照舊選單位
    place2 = {**place, "kana": None}
    item.setData(0, Qt.ItemDataRole.UserRole, validation.Entry("check", "warning", "x", "{}", "x", place2))
    v.goto()
    assert s.selection[2] == 1
