"""檢視 ▸ 工作區（studio-ui §1.4；gui-style §4；dialogs「管理工作區」、D10）：內建三種、另存、還原、重設、管理、啟動時的工作區、
還原失敗時改用內建的。"""

import pytest
from karastella_qt.settings import Settings
from karastella_studio import workspaces
from karastella_studio.app import build_main_window
from PySide6.QtWidgets import QDialog, QDockWidget


def window(qtbot, language, settings=None):
    language("zh-Hant-TW")
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.resize(1300, 800)
    win.show()
    return win


def dock(win, name):
    return win.findChild(QDockWidget, name)


def visible(win):
    return {d.objectName() for d in win.findChildren(QDockWidget) if d.objectName().startswith("dock.") and not d.isHidden()}


@pytest.fixture
def dialogs(monkeypatch):
    state = {"names": [], "seen": []}

    def ask(parent, title, current=""):
        return state["names"].pop(0) if state["names"] else None

    def run(d):
        state["seen"].append(d)
        fn = state.get("answer")
        return fn(d) if fn else QDialog.DialogCode.Accepted

    monkeypatch.setattr(workspaces.Workspaces, "ask_name", staticmethod(ask))
    monkeypatch.setattr(workspaces.Workspaces, "run", staticmethod(run))
    return state


def test_builtin_workspaces(qtbot, language, dialogs):
    win = window(qtbot, language)
    reg = win.commands
    # 啟動時是「打點」：時間軸、預覽，右下屬性／讀音／翻譯／驗證分頁；文字收起
    assert win.workspaces.current == "tap"
    assert visible(win) == {"dock.timeline", "dock.preview", "dock.properties", "dock.reading", "dock.translation", "dock.validation"}
    assert set(win.tabifiedDockWidgets(dock(win, "dock.validation"))) == {dock(win, n) for n in ("dock.properties", "dock.reading", "dock.translation")}
    reg.action("view.workspace.text").trigger()
    assert visible(win) == {"dock.timeline", "dock.text", "dock.reading", "dock.translation"}
    assert "工作區：文字整備" in win.statusBar().currentMessage()
    # 面板開關跟著工作區
    assert reg.action("view.panel.text").isChecked() and not reg.action("view.panel.preview").isChecked()
    reg.action("view.workspace.proof").trigger()
    assert visible(win) == {"dock.timeline", "dock.preview", "dock.validation"}
    # 自己關掉一個面板，再重設目前工作區：回來
    reg.action("view.panel.validation").trigger()
    assert "dock.validation" not in visible(win)
    reg.action("view.workspace.reset").trigger()
    assert "dock.validation" in visible(win)


def test_save_restore_rename_delete_and_startup(qtbot, language, tmp_path, dialogs):
    settings = Settings(tmp_path / "config")
    win = window(qtbot, language, settings)
    reg = win.commands
    reg.action("view.workspace.text").trigger()
    reg.action("view.panel.preview").trigger()  # 文字整備再多開預覽
    want = visible(win)
    dialogs["names"] = ["我的 & 配置"]
    reg.action("view.workspace.save").trigger()
    assert "已另存工作區" in win.statusBar().currentMessage()
    state, _k, _d = settings.ui_state()
    assert "我的 & 配置" in state["workspaces"]
    # 選單：自訂的接在內建後面，& 寫成 &&
    menu = win.menus["menu.view.workspace"]
    menu.aboutToShow.emit()
    custom = [a for a in menu.actions() if a.objectName() == "view.workspace.custom"]
    assert [a.text() for a in custom] == ["我的 && 配置"] and custom[0].isChecked()
    reg.action("view.workspace.proof").trigger()
    assert visible(win) != want
    menu.aboutToShow.emit()
    next(a for a in menu.actions() if a.objectName() == "view.workspace.custom").trigger()
    assert visible(win) == want
    # 內建的名稱不能用
    dialogs["names"] = ["校對"]
    reg.action("view.workspace.save").trigger()
    assert "內建工作區的名稱" in win.statusBar().currentMessage()

    # 管理：設為啟動時的工作區、重新命名、刪除；內建的不能刪
    def manage(d):
        rows = [d.list.item(i).data(0x0100) for i in range(d.list.count())]
        assert [r[0] for r in rows] == ["text", "tap", "proof", "我的 & 配置"]
        d.list.setCurrentRow(0)
        assert not d.delete_button.isEnabled() and not d.rename_button.isEnabled()
        names = [a.objectName() for a in d.build_context_menu().actions() if a.objectName()]
        assert names == ["workspaces.menu.rename", "workspaces.menu.delete", "workspaces.menu.startup"]
        d.list.setCurrentRow(3)
        d.startup_current()
        assert "★" in d.list.currentItem().text()
        dialogs["names"] = ["配置二"]
        d.rename_current()
        assert d.current_key() == "配置二"
        return QDialog.DialogCode.Accepted

    dialogs["answer"] = manage
    reg.action("view.workspace.manage").trigger()
    assert settings.load().get("general.startup_workspace") == "配置二"
    # 新開的視窗用啟動時的工作區
    win2 = window(qtbot, language, Settings(tmp_path / "config"))
    assert win2.workspaces.current == "配置二" and visible(win2) == want

    def delete(d):
        d.list.setCurrentRow(3)
        d.delete_current()
        assert d.list.count() == 3
        return QDialog.DialogCode.Accepted

    dialogs["answer"] = delete
    reg.action("view.workspace.manage").trigger()
    assert settings.load().get("general.startup_workspace") is None
    assert win.workspaces.startup() == "tap"


def test_saving_under_an_existing_name_asks_first(qtbot, language, tmp_path, dialogs, monkeypatch):
    settings = Settings(tmp_path / "config")
    win = window(qtbot, language, settings)
    reg = win.commands
    dialogs["names"] = ["配置", "配置", "配置"]
    reg.action("view.workspace.save").trigger()
    first = settings.ui_state()[0]["workspaces"]["配置"]
    asked = []
    answer = [False, True]

    def confirm(_parent, _title, text, act, *_rest, **_kw):
        asked.append((text, act))
        return answer.pop(0)

    monkeypatch.setattr(workspaces.Workspaces, "confirm", staticmethod(confirm))
    reg.action("view.workspace.proof").trigger()
    # 取消：不動
    reg.action("view.workspace.save").trigger()
    assert asked == [("工作區「配置」已經存在，要取代嗎？", "取代(&R)")]
    assert settings.ui_state()[0]["workspaces"]["配置"] == first
    # 取代
    reg.action("view.workspace.save").trigger()
    assert settings.ui_state()[0]["workspaces"]["配置"] != first


def test_unreadable_layout_falls_back(qtbot, language, tmp_path, dialogs):
    settings = Settings(tmp_path / "config")
    win = window(qtbot, language, settings)
    state, _k, _d = settings.ui_state()
    state["workspaces"] = {"舊的": {"version": 0, "state": "AAAA"}, "壞的": {"version": workspaces.LAYOUT_VERSION, "state": "!!!"}}
    assert settings.save_ui_state(state).ok
    for name in ("舊的", "壞的"):
        win.workspaces.switch(name)
        assert win.workspaces.current == "tap"
        assert "無法還原工作區" in win.statusBar().currentMessage()
        assert visible(win) == {"dock.timeline", "dock.preview", "dock.properties", "dock.reading", "dock.translation", "dock.validation"}
