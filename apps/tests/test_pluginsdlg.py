"""工具 ▸ 擴充外掛…（design/dialogs §9、D5、D6）：清單與狀態、停用與啟用（重新啟動後生效）、這次暫停的重試、搜尋路徑。

用公開的範例外掛（`cargo xtask check` 建到 target/examples/extensions/）；設定資料夾在 tmp 裡。
"""

import shutil
from pathlib import Path

import karastella
import pytest
from karastella_qt.settings import Settings
from karastella_studio import pluginsdlg
from karastella_studio.app import build_main_window
from PySide6.QtWidgets import QDialog

ROOT = Path(__file__).resolve().parents[2]
EXAMPLES = ROOT / "target" / "examples" / "extensions"
EXL = "#EXL\n00:01.00|one\n"

pytestmark = pytest.mark.skipif(not (EXAMPLES / "example-rust").is_dir(), reason="先跑 cargo xtask check 建範例外掛")


@pytest.fixture
def ui(monkeypatch):
    state = {"seen": [], "answer": None, "confirm": True, "folder": None}

    def run(d):
        state["seen"].append(d)
        return state["answer"](d) if state["answer"] else QDialog.DialogCode.Accepted

    monkeypatch.setattr(pluginsdlg.PluginsUI, "run", staticmethod(run))
    monkeypatch.setattr(pluginsdlg.PluginsUI, "confirm", staticmethod(lambda *a: state["confirm"]))
    monkeypatch.setattr(pluginsdlg.PluginsUI, "pick_folder", staticmethod(lambda *a: state["folder"]))
    return state


def window(qtbot, language, settings, plugins):
    language("zh-Hant-TW")
    win = build_main_window(plugins=plugins, settings=settings)
    qtbot.addWidget(win)
    win.show()
    return win


def rows(d):
    return {d.list.topLevelItem(i).data(0, 0x0100)["id"]: d.list.topLevelItem(i) for i in range(d.list.topLevelItemCount())}


def test_list_toggle_and_paths(qtbot, language, tmp_path, ui):
    # 外掛資料夾複製到 tmp：再加一個描述檔壞掉的、一個重複的
    ext = tmp_path / "ext"
    shutil.copytree(EXAMPLES, ext)
    bad = ext / "broken"
    bad.mkdir()
    (bad / "karastella-plugin.toml").write_text("not = [valid", encoding="utf-8")
    dup = tmp_path / "ext2"
    shutil.copytree(EXAMPLES / "example-c", dup / "example-c")
    config = tmp_path / "config"
    settings = Settings(config)
    plugins = karastella.Plugins([str(ext), str(dup)], config_dir=str(config))
    # 讀一個檔，讓外掛載入
    f = tmp_path / "work" / "song.exl"
    f.parent.mkdir()
    f.write_text(EXL, encoding="utf-8")
    karastella.Session.open(str(f), plugins=plugins)
    win = window(qtbot, language, settings, plugins)
    win.workdir = type("W", (), {"path": tmp_path / "work", "usable": True})()
    seen = {}

    def look(d):
        r = rows(d)
        items = [d.list.topLevelItem(i) for i in range(d.list.topLevelItemCount())]
        seen["ids"] = sorted(it.data(0, 0x0100)["id"] for it in items)
        seen["states"] = {k: v.text(3) for k, v in r.items()}
        seen["dup"] = [it.text(3) for it in items if it.data(0, 0x0100)["state"] == "duplicate"]
        seen["formats"] = r["example-rust"].text(1)
        # 停用 example-rust：寫進設定，標「重新啟動後停用」
        d.list.setCurrentItem(r["example-rust"])
        assert d.toggle_button.text().startswith("停用")
        d.toggle_current()
        seen["after"] = rows(d)["example-rust"].text(3)
        seen["note"] = d.note.text()
        # 描述檔壞掉的、重複的不能停用
        d.list.setCurrentItem(rows(d)["broken"])
        seen["broken_toggle"] = d.toggle_button.isEnabled()
        seen["menu"] = [a.objectName() for a in d.plugin_menu().actions() if a.objectName()]
        # 搜尋路徑：工作目錄裡的不行；工作目錄以外的可以；上移、移除
        ui["folder"] = str(tmp_path / "work" / "sub")
        d.add_path()
        seen["inside"] = d.note.text()
        other = tmp_path / "more"
        other.mkdir()
        ui["folder"] = str(other)
        d.add_path()
        seen["paths"] = d._paths()
        d.paths.setCurrentRow(len(d._paths()) - 1)
        d.move_path(-1)
        seen["moved"] = d._paths()
        seen["path_menu"] = [a.objectName() for a in d.path_menu().actions() if a.objectName()]
        d.paths.setCurrentRow(0)
        d.remove_path()
        seen["removed"] = d._paths()
        # 取消說明：不加
        ui["confirm"] = False
        n = len(d._paths())
        d.add_path()
        seen["cancelled"] = len(d._paths()) == n
        return QDialog.DialogCode.Accepted

    ui["answer"] = look
    win.commands.action("tools.plugins").trigger()
    assert seen["ids"] == ["broken", "example-c", "example-c", "example-rust"]
    assert seen["states"]["example-rust"] in ("已載入", "可用（尚未使用）")
    assert seen["states"]["broken"].startswith("描述檔不符，拒絕載入")
    assert len(seen["dup"]) == 1 and seen["dup"][0].startswith("重複而略過")
    assert "（讀寫）" in seen["formats"] or "（唯讀）" in seen["formats"]
    assert "重新啟動後停用" in seen["after"] and "重新啟動" in seen["note"]
    assert settings.load().get("plugins.disabled") == ["example-rust"]
    assert seen["broken_toggle"] is False
    assert seen["menu"] == ["plugins.menu.toggle", "plugins.menu.open", "plugins.menu.copy"]
    assert "互相包含" in seen["inside"]
    assert seen["paths"] == ["extensions", str(tmp_path / "more")]
    assert seen["moved"] == [str(tmp_path / "more"), "extensions"]
    assert seen["path_menu"] == ["plugins.menu.add", "plugins.menu.remove", "plugins.menu.up", "plugins.menu.down"]
    assert seen["removed"] == ["extensions"]
    assert seen["cancelled"]
    assert settings.load().get("plugins.search_paths") == ["extensions"]
    # 重新掃描（＝重新啟動）：停用的外掛標「已停用」，可以再啟用
    plugins2 = karastella.Plugins([str(ext)], config_dir=str(config))
    win2 = window(qtbot, language, settings, plugins2)

    def again(d):
        r = rows(d)
        seen["state2"] = r["example-rust"].text(3)
        d.list.setCurrentItem(r["example-rust"])
        assert d.toggle_button.text().startswith("啟用")
        d.toggle_current()
        seen["state3"] = rows(d)["example-rust"].text(3)
        return QDialog.DialogCode.Accepted

    ui["answer"] = again
    win2.commands.action("tools.plugins").trigger()
    assert seen["state2"] == "已停用"
    assert "重新啟動後啟用" in seen["state3"]
    assert settings.load().get("plugins.disabled") == []


def test_state_texts():
    assert pluginsdlg.state_text({"state": "load_failed", "reason": "api_mismatch"}) == "版本不符，拒絕載入"
    assert pluginsdlg.state_text({"state": "load_failed", "reason": "imports"}) == "模組不符，拒絕載入"
    assert pluginsdlg.state_text({"state": "suspended"}) == "本次暫停（可重試）"
    assert pluginsdlg.state_text({"state": "duplicate", "kept": "X"}) == "重複而略過（使用的是 X）"


def test_retry_a_suspended_plugin(qtbot, language, tmp_path, ui, monkeypatch):
    win = window(qtbot, language, Settings(tmp_path / "config"), None)
    state = {"suspended": True, "resumed": []}

    def details():
        st = "suspended" if state["suspended"] else "loaded"
        return [{"id": "x", "name": "X", "version": "1", "formats": [("ext:x:t", "T", True, False)], "folder": str(tmp_path), "state": st}]

    def resume(pid):
        state["resumed"].append(pid)
        state["suspended"] = False
        return True

    monkeypatch.setattr(win.plugins_ui, "details", details)
    monkeypatch.setattr(win.plugins_ui, "resume", resume)
    seen = {}

    def look(d):
        seen["before"] = (d.retry_button.isEnabled(), d.list.topLevelItem(0).text(3), d.list.topLevelItem(0).text(1))
        d.retry_current()
        seen["after"] = (d.retry_button.isEnabled(), d.list.topLevelItem(0).text(3), d.note.text())
        return QDialog.DialogCode.Accepted

    ui["answer"] = look
    win.commands.action("tools.plugins").trigger()
    assert seen["before"] == (True, "本次暫停（可重試）", "T（唯讀）")
    assert seen["after"][0] is False and seen["after"][1] == "已載入" and "已解除" in seen["after"][2]
    assert state["resumed"] == ["x"]
