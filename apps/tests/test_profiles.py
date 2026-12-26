"""工具 ▸ 慣例 Profile ▸（dialogs §9；settings §8.3；D14）：另存目前設定、子選單的清單＝套用、default 回到內建預設、
管理（重新命名、刪除、匯出到工作目錄、匯入先驗證）、名稱有「.」也能用。對話框不真的叫出來。"""

import pytest
from karastella_qt.settings import Settings
from karastella_qt.workdir import Workdir
from karastella_studio import profiles
from karastella_studio.app import build_main_window
from PySide6.QtWidgets import QDialog


@pytest.fixture
def studio(qtbot, language, tmp_path, monkeypatch):
    language("zh-Hant-TW")
    settings = Settings(tmp_path / "config")
    work = tmp_path / "work"
    work.mkdir()
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.workdir = Workdir(work, "ok")
    state = {"names": [], "confirm": True, "dialog": None}
    monkeypatch.setattr(profiles.Profiles, "ask_name", staticmethod(lambda parent, title, text="": state["names"].pop(0)))
    monkeypatch.setattr(profiles.Profiles, "confirm", staticmethod(lambda parent, title, text: state["confirm"]))
    return win, settings, work, state


def test_save_list_apply_and_default(qtbot, studio):
    win, settings, _work, state = studio
    assert settings.save({"conventions.recognize_prefix": True, "conventions.recognize_split": False}).ok
    state["names"] = ["歌.v1"]
    win.commands.action("tools.conventions.save").trigger()
    got = settings.profiles()
    assert set(got) == {"歌.v1"} and got["歌.v1"]["recognize_prefix"] is True and got["歌.v1"]["recognize_split"] is False
    assert settings.load().get("conventions.profile") == "歌.v1"
    # 改了之後，從子選單套用回來
    assert settings.save({"conventions.recognize_prefix": False}).ok
    menu = win.menus[profiles.MENU]
    win.profiles.fill_menu(menu)
    names = [a.objectName() for a in menu.actions() if a.objectName().startswith("conventions.profile.")]
    assert names == ["conventions.profile.default", "conventions.profile.歌.v1"]
    next(a for a in menu.actions() if a.objectName() == "conventions.profile.歌.v1").trigger()
    assert settings.load().get("conventions.recognize_prefix") is True
    # default：回到內建預設（拿掉這些鍵）
    win.profiles.apply("default")
    loaded = settings.load()
    assert loaded.get("conventions.recognize_prefix") is None and loaded.get("conventions.profile") is None
    # 內建的名稱不能用；同名不取代
    state["names"] = ["default"]
    win.commands.action("tools.conventions.save").trigger()
    assert "內建" in win.statusBar().currentMessage()
    state["names"], state["confirm"] = ["歌.v1"], False
    win.commands.action("tools.conventions.save").trigger()
    assert settings.profiles()["歌.v1"]["recognize_prefix"] is True


def test_manage_rename_delete_export_import(qtbot, studio, monkeypatch):
    win, settings, work, state = studio
    state["names"] = ["a"]
    win.commands.action("tools.conventions.save").trigger()
    seen = {}

    def manage(d):
        seen["items"] = [d.list.item(i).data(0x0100) for i in range(d.list.count())]
        # 內建的不能改名、刪除、匯出
        d.list.setCurrentRow(0)
        seen["builtin"] = [d.buttons[k].isEnabled() for k in ("apply", "rename", "delete", "export")]
        seen["menu"] = [a.objectName() for a in d.build_context_menu().actions() if a.objectName()]
        d.list.setCurrentRow(1)
        state["names"] = ["b"]
        d.rename_current()
        seen["after_rename"] = (d.chosen(), settings.load().get("conventions.profile"))
        out = work / "b.toml"
        monkeypatch.setattr(profiles.Profiles, "pick_export", lambda self, parent, name: out)
        d.export_current()
        seen["exported"] = out.read_text(encoding="utf-8")
        d.delete_current()
        seen["after_delete"] = [d.list.item(i).data(0x0100) for i in range(d.list.count())]
        monkeypatch.setattr(profiles.Profiles, "pick_import", lambda self, parent: out)
        d.import_current()
        seen["after_import"] = d.chosen()
        return QDialog.DialogCode.Accepted

    monkeypatch.setattr(profiles.Profiles, "run", staticmethod(manage))
    win.commands.action("tools.conventions.manage").trigger()
    assert seen["items"] == ["default", "a"]
    assert seen["builtin"] == [True, False, False, False]
    assert seen["menu"] == ["profiles.menu.apply", "profiles.menu.rename", "profiles.menu.delete", "profiles.menu.export"]
    # 改名時目前的 Profile 跟著改名；刪掉目前的那一個時回到 default
    assert seen["after_rename"] == ("b", "b")
    assert settings.load().get("conventions.profile") is None
    assert seen["exported"].startswith('[conventions.profiles."b"]')
    assert seen["after_delete"] == ["default"]
    assert seen["after_import"] == "b" and "b" in settings.profiles()


def test_import_rejects_junk(qtbot, studio, monkeypatch, tmp_path):
    win, settings, _work, _state = studio
    junk = tmp_path / "junk.toml"
    junk.write_text("[conventions.profiles.x]\nnot_a_key = 1\n[output]\nformat = 'srt'\n", encoding="utf-8")
    monkeypatch.setattr(profiles.Profiles, "pick_import", lambda self, parent: junk)
    assert win.profiles.import_profiles() == []
    assert "沒有可用" in win.statusBar().currentMessage()
    big = tmp_path / "big.toml"
    big.write_bytes(b"#" * (70 * 1024))
    monkeypatch.setattr(profiles.Profiles, "pick_import", lambda self, parent: big)
    assert win.profiles.import_profiles() == []
    assert settings.profiles() == {}
