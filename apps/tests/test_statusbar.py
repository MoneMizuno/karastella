"""狀態列的固定欄位（studio-ui §1.6；S22）：「檢視 ▸ 狀態列欄位 ▸」各欄的勾選（記在介面狀態）、專案與未存變更、
點一下的指令、狀態列的右鍵依欄位多出的項目。點一下會開對話框或檔案總管，所以只檢查接上的是哪個指令。"""

from karastella_qt.settings import Settings
from karastella_studio import statusbar
from karastella_studio.app import build_main_window

TEXT = "[00:01.00]<00:01.00>あ<00:01.40>い<00:01.80>\n"


def test_fields_menu_persist_and_context(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    settings = Settings(tmp_path / "config")
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.show()
    sf = win.status_fields
    menu = win.menus["menu.view.statusFields"]
    sf.fill_menu(menu)
    names = [a.objectName() for a in menu.actions()]
    assert names == [f"view.statusFields.{k}" for k in statusbar.KEYS]
    # 收起「輸出格式」：欄位不見、記在介面狀態
    next(a for a in menu.actions() if a.objectName() == "view.statusFields.format").setChecked(False)
    assert win.document.format_label.isHidden()
    state, _k, _d = settings.ui_state()
    assert state["status_fields"]["format"] is False
    win2 = build_main_window(settings=settings)
    qtbot.addWidget(win2)
    assert win2.document.format_label.isHidden() and not win2.transport.device_label.isHidden()
    # 點一下的指令
    assert win.document.format_label.property("statusCommand") == "file.export"
    assert win.transport.device_label.property("statusCommand") == "play.calibrate"
    # 右鍵：輸出裝置欄多延遲校正、輸出裝置 ▸
    m = sf.build_context_menu(win.transport.device_label)
    acts = m.actions()
    assert acts[0].menu() is menu
    assert win.commands.action("play.calibrate") in acts
    assert any(a.menu() is win.menus["menu.play.device"] for a in acts)
    m2 = sf.build_context_menu(win.validation.counts)
    assert win.commands.action("view.panel.validation") in m2.actions()


def test_project_field_shows_name_and_unsaved(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    assert win.status_fields.project.text() == "未命名"
    lrc = tmp_path / "song.lrc"
    lrc.write_text(TEXT, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    assert win.status_fields.project.text() == "song.lrc"
    s = win.document.session
    r = s.rows(0, 1)[0]
    s.select(r[1], r[2], 0)
    win.editing.run(lambda s: s.nudge(10))
    assert win.status_fields.project.text() == "song.lrc ●"
