"""即時預覽（overlay-design §2；「打點中預覽跟著打點跳」；studio-ui §3.2 S18）。

播放的部分用靜音的合成 WAV、音量 0；這台電腦沒有輸出裝置時略過。只看預覽收到的顯示視圖，不截取畫面。
"""

import json

import karastella
from karastella_studio.app import build_main_window
from PySide6.QtCore import QCoreApplication, QEvent, QPointF, Qt
from PySide6.QtGui import QAccessible, QMouseEvent
from PySide6.QtWidgets import QDockWidget
from test_transport import make_wav, needs_output

# 合成的假名（不是歌詞）
LYRICS = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n[00:03.00]<00:03.00>う<00:03.50>え<00:04.00>\n"


def test_core_scene_roles_and_range(tmp_path):
    lrc = tmp_path / "a.lrc"
    lrc.write_text(LYRICS, encoding="utf-8")
    s = karastella.Session.open(str(lrc))
    scene, lo, hi = s.display_scene(1200)
    scene = json.loads(scene)
    assert scene["v"] == 2 and [r["role"] for r in scene["rows"]] == ["main", "next"]
    assert scene["rows"][0]["units"][1] == {"runs": [{"text": "い", "font": "ja"}], "start": 1500, "end": 2000}
    assert (lo, hi) == (1000, 3000)
    # 核心算出的顯示視圖通過渲染模組的檢查（第 2 版）
    from karastella_qt.render.host import check_scene

    check_scene(scene)
    scene, lo, hi = s.display_scene(0)
    # 第一行之前：照第一行開始時的版面擺好（第一行在最上面、還沒唱）
    assert [r["role"] for r in json.loads(scene)["rows"]] == ["main", "next"] and lo is None


def open_window(qtbot, language, tmp_path, audio=True):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    win.transport.set_volume(0)
    lrc = tmp_path / "song.lrc"
    lrc.write_text(LYRICS, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    if audio:
        win.transport.load_path(make_wav(tmp_path / "s.wav", 6.0))
        qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    return win


def record(win, monkeypatch):
    calls = []
    host = win.preview.host
    orig = host.show

    def show(scene, ms, playing, rate=1.0):
        calls.append(([r["role"] for r in scene["rows"]], ms, playing))
        orig(scene, ms, playing, rate)

    monkeypatch.setattr(host, "show", show)
    return calls


def test_preview_panel_and_menu(qtbot, language, tmp_path, monkeypatch):
    win = open_window(qtbot, language, tmp_path, audio=False)
    # 預覽是另一個原生視窗：報讀軟體念得出它是什麼
    face = QAccessible.queryAccessibleInterface(win.preview.host.view)
    assert face.text(QAccessible.Text.Name) == "即時預覽"
    p = win.preview
    assert p.failed is None and win.findChild(QDockWidget, "dock.preview") is not None
    assert win.commands.action("view.panel.preview").isChecked()
    calls = record(win, monkeypatch)
    # 編輯之後重算
    s = win.document.session
    row = s.rows(0, 1)[0]
    win.editing.on_click(row[1], row[2], 0)
    win.commands.action("tag.nudge.plus10").trigger()
    assert calls and calls[-1][0] == ["main", "next"]
    # S18：即時預覽 ▸ ― 讀音顯示 ▸ ― 編輯獨立外觀… ― 播放／暫停
    acts = p.build_context_menu().actions()
    assert [a.menu() for a in acts if a.menu() is not None] == [win.menus["menu.view.preview"], win.menus["menu.view.reading"]]
    assert [a.objectName() for a in acts if a.menu() is None and not a.isSeparator()] == ["view.preview.look.edit", "play.toggle"]
    # 真的用滑鼠右鍵點預覽（原生視窗）也叫得出選單：外框的 contextMenuEvent 收不到這一下（SP5 人工確認時的情況），
    # 要靠 QML 裡的 MouseArea 轉給 Python
    # （選單本身不真的叫出來：exec 會停在那裡等使用者；改接一個記錄的）
    asked = []
    root = p.host.root
    root.contextMenuRequested.disconnect(p.context_menu)
    root.contextMenuRequested.connect(lambda: asked.append(1))
    view = p.host.view
    # 根節點跟著視窗大小（只靠 SizeRootObjectToView 時曾停在 0×0）
    assert (root.width(), root.height()) == (view.width(), view.height()) and view.width() > 0
    # 直接把右鍵的按下與放開送給預覽的原生視窗（QQuickWindow 照項目的位置交給 MouseArea），不必等它在桌面上露出來
    # （桌面被別的東西佔著時可能一直等不到）。把 MouseArea 改成只收左鍵時這一項會失敗。
    pos = QPointF(view.width() / 2, view.height() / 2)
    for kind in (QEvent.Type.MouseButtonPress, QEvent.Type.MouseButtonRelease):
        ev = QMouseEvent(kind, pos, view.mapToGlobal(pos), Qt.MouseButton.RightButton,
                         Qt.MouseButton.RightButton if kind == QEvent.Type.MouseButtonPress else Qt.MouseButton.NoButton,
                         Qt.KeyboardModifier.NoModifier)
        QCoreApplication.sendEvent(view, ev)
    qtbot.waitUntil(lambda: asked == [1], timeout=3000)


@needs_output
def test_preview_follows_playhead_and_taps(qtbot, language, tmp_path, monkeypatch):
    win = open_window(qtbot, language, tmp_path)
    p, t, tap = win.preview, win.transport, win.tapping
    calls = record(win, monkeypatch)
    t.seek(1200)
    qtbot.waitUntil(lambda: p._range == (1000, 3000), timeout=3000)
    assert calls[-1][0] == ["main", "next"]
    # 播放中：照時間掃（playing=True）；走進下一行時重算
    t.play_from(2800)
    qtbot.waitUntil(lambda: p._range is not None and p._range[0] == 3000, timeout=3000)
    assert calls[-1][2] is True and calls[-1][0] == ["main"]
    t.toggle()
    # 打點中：不照時間掃；每蓋一下停在蓋下去的位置
    table = win.document.table
    table.setFocus()
    qtbot.waitUntil(table.hasFocus, timeout=3000)
    tap.preroll_s = 0
    t.seek(0)
    assert not p.tap_badge.isVisibleTo(p.panel)
    qtbot.keyClick(table, Qt.Key.Key_T, Qt.KeyboardModifier.ControlModifier)
    # 打點中的標示（暫定，PV-4）
    assert p.tap_badge.isVisibleTo(p.panel)
    qtbot.keyClick(table, Qt.Key.Key_2)
    qtbot.keyClick(table, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: t.position_ms() > 1200, timeout=3000)
    qtbot.keyClick(table, Qt.Key.Key_F)
    roles, ms, playing = calls[-1]
    assert playing is False and roles[0] == "main" and 1000 <= ms <= 2500
    qtbot.keyClick(table, Qt.Key.Key_Space)
    qtbot.keyClick(table, Qt.Key.Key_Escape)
    assert not p.tap_badge.isVisibleTo(p.panel)


def test_preview_style_translation_and_font(qtbot, language, tmp_path, cross_app_messages):
    from karastella_qt.settings import Settings
    from karastella_studio import preview as preview_mod
    from karastella_studio.app import build_main_window

    language("zh-Hant-TW")
    settings = Settings(tmp_path / "config")
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    p = win.preview
    reg = win.commands
    assert p.style == "ktv" and reg.action("view.preview.style.ktv").isChecked()
    reg.action("view.preview.style.window").trigger()
    assert p.style == "window" and not reg.action("view.preview.style.ktv").isChecked()
    # 預設「符合預覽框」；固定比例時放大一格 10%
    assert p.size_mode == "fit" and reg.action("view.preview.size.fit").isChecked()
    reg.action("view.preview.size.fixed").trigger()
    reg.action("view.preview.fontSize.in").trigger()
    assert p.scale == 110 and abs(p.host.root.property("fontSize") - preview_mod.FONT_BASE * 1.1) < 1e-6
    reg.action("view.preview.translation").setChecked(False)
    reg.action("view.preview.settings").trigger()
    # 預覽設定…＝開桌面歌詞設定的「字型與語系」頁（沒在執行就先啟動）
    assert "桌面歌詞" in win.statusBar().currentMessage()
    assert cross_app_messages["launched"][-1] == ("lyrics", ["--open-settings=fonts"])
    assert settings.load().get("preview") == {"style": "window", "size": "fixed", "font_scale": 110, "translation": False}
    # 下次開：照記住的
    win2 = build_main_window(settings=settings)
    qtbot.addWidget(win2)
    assert win2.preview.style == "window" and win2.preview.scale == 110 and not win2.preview.show_translation
    assert win2.preview.size_mode == "fixed"
    reg2 = win2.commands
    # 重設＝回到符合預覽框
    reg2.action("view.preview.fontSize.reset").trigger()
    assert win2.preview.size_mode == "fit" and reg2.action("view.preview.size.fit").isChecked()


# 歌詞檔自己的偏移：[offset:+500]＝提早 0.5 秒（有效時間包含檔內偏移）
OFFSET_LYRICS = "[offset:+500]\n" + LYRICS


def test_file_offset_is_in_the_scene(tmp_path):
    lrc = tmp_path / "offset.lrc"
    lrc.write_text(OFFSET_LYRICS, encoding="utf-8")
    s = karastella.Session.open(str(lrc))
    scene, lo, hi = s.display_scene(1200)
    scene = json.loads(scene)
    # 第一行 1.0 秒→0.5 秒、第二行 3.0 秒→2.5 秒；每個字也一樣提早
    assert (lo, hi) == (500, 2500)
    assert [r["role"] for r in scene["rows"]] == ["main", "next"]
    units = scene["rows"][0]["units"]
    assert [(u["start"], u["end"]) for u in units] == [(500, 1000), (1000, 1500)]


@needs_output
def test_preview_follows_the_file_offset(qtbot, language, tmp_path, monkeypatch):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    win.transport.set_volume(0)
    lrc = tmp_path / "offset.lrc"
    lrc.write_text(OFFSET_LYRICS, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    win.transport.load_path(make_wav(tmp_path / "s.wav", 6.0))
    qtbot.waitUntil(lambda: win.transport.state == "ready", timeout=10_000)
    p, t = win.preview, win.transport
    calls = record(win, monkeypatch)
    # 歌曲的 2.6 秒：已經是第二行（2.5 秒起），不是第一行
    t.seek(2600)
    qtbot.waitUntil(lambda: p._range is not None and p._range[0] == 2500, timeout=3000)
    assert calls[-1][0] == ["main"]


def test_preview_follows_the_lyrics_line_flow(qtbot, language, tmp_path):
    """Studio 的預覽跟著桌面歌詞的換句方式與顯示行數。"""
    from karastella_qt.settings import Settings
    from karastella_studio.app import build_main_window

    language("zh-Hant-TW")
    settings = Settings(tmp_path / "config")
    assert settings.save({"overlay.line_flow": "slots", "overlay.lines_shown": 3, "overlay.part_style": "dim_small", "overlay.emphasis_style": "large"}).ok
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    p = win.preview
    p.apply_fonts()
    # 標成伴唱、強調的字也照桌面歌詞的設定畫（PV-570）
    assert p.host.root.property("partScale") < 1 < p.host.root.property("emphasisScale") and not p.host.root.property("emphasisLine")
    lrc = tmp_path / "s.lrc"
    lrc.write_text(LYRICS, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    t = p._timing()
    assert (t["flow"], t["lines"]) == ("slots", 3)
    scene, _lo, _hi = win.document.session.display_scene(1200, **t)
    assert all("cell" in r for r in json.loads(scene)["rows"])


def ergo_window(qtbot, language, tmp_path, settings=None):
    from karastella_qt.settings import Settings
    from karastella_studio.app import build_main_window

    language("zh-Hant-TW")
    settings = settings or Settings(tmp_path / "config")
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.resize(1400, 900)
    win.show()
    lrc = tmp_path / "song.lrc"
    lrc.write_text(LYRICS, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    qtbot.waitExposed(win)
    return win, settings


def test_preview_position(qtbot, language, tmp_path, cross_app_messages):
    """預覽位置：右側（預設）／上方／收起；選了就搬過去、記在設定；收起後從「面板」打開，位置跟著它停的地方。"""
    from PySide6.QtCore import Qt

    win, settings = ergo_window(qtbot, language, tmp_path)
    p, reg = win.preview, win.commands
    assert p.position == "right" and reg.action("view.preview.position.right").isChecked()
    assert win.dockWidgetArea(p.dock) == Qt.DockWidgetArea.RightDockWidgetArea
    reg.action("view.preview.position.top").trigger()
    assert win.dockWidgetArea(p.dock) == Qt.DockWidgetArea.TopDockWidgetArea and p.dock.isVisible()
    assert settings.load().get("preview.position") == "top"
    # 內建工作區重排之後照設定放
    reg.action("view.workspace.proof").trigger()
    assert win.dockWidgetArea(p.dock) == Qt.DockWidgetArea.TopDockWidgetArea
    reg.action("view.preview.position.hidden").trigger()
    assert not p.dock.isVisible() and not reg.action("view.panel.preview").isChecked()
    reg.action("view.panel.preview").setChecked(True)
    assert p.dock.isVisible() and p.position == "top" and reg.action("view.preview.position.top").isChecked()
    reg.action("view.preview.position.right").trigger()
    assert win.dockWidgetArea(p.dock) == Qt.DockWidgetArea.RightDockWidgetArea


def test_preview_looks(qtbot, language, tmp_path, cross_app_messages):
    """外觀：跟隨桌面歌詞（預設）／獨立設定（第一次選時先抄桌面歌詞的外觀）／精簡條（只有目前與下一行、沒有翻譯）。"""
    from karastella_qt.settings import Settings

    settings = Settings(tmp_path / "config")
    assert settings.save({"overlay.font_scale": 130, "overlay.align": "left", "overlay.mode": "window"}).ok
    win, _ = ergo_window(qtbot, language, tmp_path, settings)
    p, reg = win.preview, win.commands
    assert p.look == "follow"
    shown = []
    real = p.host.show
    p.host.show = lambda scene, *a, **k: (shown.append(scene), real(scene, *a, **k))[1]
    reg.action("view.preview.look.compact").trigger()
    assert p.look == "compact" and settings.load().get("preview.look") == "compact"
    roles = {r.get("role") for r in shown[-1].get("rows", [])}
    assert not roles & {"translation", "romanization"}
    # 獨立設定：第一次選時抄桌面歌詞的外觀（位置、行為那些不抄）
    reg.action("view.preview.look.custom").trigger()
    custom = settings.load().get("preview.custom")
    assert custom["font_scale"] == 130 and custom["align"] == "left" and "mode" not in custom
    # 之後兩邊各改各的：桌面歌詞改了，獨立設定不跟
    assert settings.save({"overlay.align": "right"}).ok
    p.apply_fonts()
    assert p.host.root.property("align") == "left"
    # 和桌面歌詞同大：獨立設定時照獨立設定的字級
    reg.action("view.preview.size.overlay").trigger()
    assert p.host._scale == 130
    # 從桌面歌詞複製：再抄一次
    reg.action("view.preview.look.copy").trigger()
    assert settings.load().get("preview.custom")["align"] == "right"
    assert p.host.root.property("align") == "right"
    reg.action("view.preview.look.follow").trigger()
    assert p.look == "follow"


def test_preview_size_fits_the_frame_and_ctrl_wheel(qtbot, language, tmp_path, cross_app_messages):
    """大小：符合預覽框（預設）——內容的寬高放得進框；預覽上 Ctrl＋滾輪切成固定比例、一格 10%。"""
    from PySide6.QtCore import QPoint, QPointF, Qt
    from PySide6.QtGui import QWheelEvent

    win, settings = ergo_window(qtbot, language, tmp_path)
    p = win.preview
    h = p.host
    qtbot.waitUntil(lambda: h.view.width() > 50 and h.view.height() > 50, timeout=5000)
    p.refresh()
    assert p.size_mode == "fit"
    # 排版是下一輪的事：等內容收斂到放得進框（前面那一頁）
    qtbot.waitUntil(lambda: float(h.root.implicitHeight()) <= h.view.height() and float(h.root.implicitWidth()) <= h.view.width() + 1, timeout=3000)
    # 框變大：字跟著放大
    small = h._scale
    win.resizeDocks([p.dock], [p.dock.width() + 300], Qt.Orientation.Horizontal)
    qtbot.waitUntil(lambda: h._scale > small, timeout=3000)
    pos = QPointF(10, 10)
    e = QWheelEvent(pos, pos, QPoint(0, 0), QPoint(0, 120), Qt.MouseButton.NoButton, Qt.KeyboardModifier.ControlModifier,
                    Qt.ScrollPhase.NoScrollPhase, False)
    before = p.current_percent()
    assert p.eventFilter(h.view, e)
    assert p.size_mode == "fixed" and p.scale == max(50, min(200, round(before / 10) * 10 + 10))
    assert settings.load().get("preview.size") == "fixed"
    assert "預覽字級" in win.statusBar().currentMessage()
    # 不加 Ctrl 的滾輪不攔
    e2 = QWheelEvent(pos, pos, QPoint(0, 0), QPoint(0, 120), Qt.MouseButton.NoButton, Qt.KeyboardModifier.NoModifier,
                     Qt.ScrollPhase.NoScrollPhase, False)
    assert not p.eventFilter(h.view, e2)


def test_a_long_line_is_fitted_at_once(qtbot, language, tmp_path, monkeypatch, cross_app_messages):
    """英文歌的行比預覽框寬很多：字級一次就縮到放得下，不是一點一點慢慢變小。"""
    win, _settings = ergo_window(qtbot, language, tmp_path)
    p = win.preview
    h = p.host
    qtbot.waitUntil(lambda: h.view.width() > 50 and h.view.height() > 50, timeout=5000)
    f = tmp_path / "long.lrc"
    f.write_text("[00:01.00]too wide for it\n[00:05.00]next\n", encoding="utf-8")
    seen = []
    real = h.set_scale
    monkeypatch.setattr(h, "set_scale", lambda v: (seen.append(v), real(v))[1])
    win.document.open_path(f)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    qtbot.waitUntil(lambda: bool(seen) and 0 < h.full_size()[0] <= h.view.width(), timeout=5000)
    qtbot.wait(300)
    # 最後的字級只差最後一次的微調；中間不會縮過頭又放大
    assert h.full_size()[0] <= h.view.width() and len(seen) <= 3 and min(seen) >= seen[-1] * 0.97, seen


def test_preview_look_editor(qtbot, language, tmp_path, monkeypatch, cross_app_messages):
    """編輯獨立外觀（studio-ergonomics §5.1）：外觀不是獨立設定時先切過去（第一次抄桌面歌詞）；
    只有顯示、字型與語系、樣式包三頁，和預覽無關的欄藏起來，樣式包只能套用；改了即時套用到預覽，確定才寫 `[preview.custom]`、
    取消回到原樣；「從桌面歌詞複製外觀」也是確定才存。桌面歌詞的 `[overlay]` 一律不動。"""
    from karastella_qt.settings import Settings
    from karastella_studio import preview as preview_mod
    from PySide6.QtWidgets import QDialog, QPushButton

    settings = Settings(tmp_path / "config")
    assert settings.save({"overlay.align": "left", "overlay.font_scale": 130}).ok
    win, _ = ergo_window(qtbot, language, tmp_path, settings)
    p, reg = win.preview, win.commands
    assert p.look == "follow"
    seen = []
    answer = {"fn": None}

    def fake(d):
        seen.append(d)
        return answer["fn"](d)

    monkeypatch.setattr(preview_mod.Preview, "run_look", staticmethod(fake))

    def first(d):
        # 先切成獨立設定，抄了桌面歌詞的外觀
        assert p.look == "custom" and reg.action("view.preview.look.custom").isChecked()
        assert settings.load().get("preview.custom")["align"] == "left"
        assert d.page_keys == ["display", "fonts", "skins"]
        assert d.windowTitle() == "預覽外觀（獨立設定）"
        for key in ("overlay.mode", "overlay.topmost", "overlay.opacity", "overlay.font_scale", "overlay.when_no_lyrics",
                    "overlay.reading_display", "conventions.recognize_prefix"):
            assert d.widgets[key].isHidden(), key
        for key in ("overlay.align", "overlay.line_flow", "overlay.singer_style", "overlay.interlude_hint"):
            assert not d.widgets[key].isHidden(), key
        # 欄後面的說明一起藏（辨識演唱者前綴那一段）
        assert all(n.isHidden() for n in d.notes["conventions.recognize_prefix"])
        # 樣式包：只有套用
        assert not d.findChild(QPushButton, "lyricsSettings.skins.apply").isHidden()
        for k in ("import", "delete", "folder"):
            assert d.findChild(QPushButton, f"lyricsSettings.skins.{k}").isHidden()
            assert not d.skin_actions[k].isEnabled()
        menu = d._skin_menu(d.skin_list.rect().center())
        assert [a.objectName() for a in menu.actions() if not a.isSeparator()] == ["skins.apply"]
        menu.close()
        # 改了即時套用到預覽，設定檔還沒動
        box = d.widgets["overlay.align"]
        box.setCurrentIndex(box.findData("right"))
        assert p.host.root.property("align") == "right"
        assert settings.load().get("preview.custom")["align"] == "left"
        d.accept()
        return QDialog.DialogCode.Accepted

    answer["fn"] = first
    reg.action("view.preview.look.edit").trigger()
    assert len(seen) == 1
    assert settings.load().get("preview.custom")["align"] == "right"
    assert settings.load().get("overlay.align") == "left"
    assert p.live_custom is None and p.host.root.property("align") == "right"

    def cancel(d):
        box = d.widgets["overlay.align"]
        box.setCurrentIndex(box.findData("center"))
        assert p.host.root.property("align") == "center"
        d.reject()
        return QDialog.DialogCode.Rejected

    answer["fn"] = cancel
    reg.action("view.preview.look.edit").trigger()
    assert settings.load().get("preview.custom")["align"] == "right"
    assert p.host.root.property("align") == "right"

    def copy_then_cancel(d):
        # 從桌面歌詞複製：畫面上的欄位與預覽都換成桌面歌詞的，取消就回去
        d.copy_button.click()
        assert d.widgets["overlay.align"].currentData() == "left"
        assert p.host.root.property("align") == "left"
        d.reject()
        return QDialog.DialogCode.Rejected

    answer["fn"] = copy_then_cancel
    reg.action("view.preview.look.edit").trigger()
    assert settings.load().get("preview.custom")["align"] == "right"
    assert p.host.root.property("align") == "right"

    def copy_then_ok(d):
        d.copy_button.click()
        d.accept()
        return QDialog.DialogCode.Accepted

    answer["fn"] = copy_then_ok
    reg.action("view.preview.look.edit").trigger()
    custom = settings.load().get("preview.custom")
    assert custom["align"] == "left" and custom["font_scale"] == 130 and "mode" not in custom
    assert p.host.root.property("align") == "left"
