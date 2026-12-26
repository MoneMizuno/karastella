"""說明 ▸ 授權與第三方聲明（design/dialogs §10）：清單、各項的授權全文、套件沒附授權檔時照實寫、LGPL 全文待附的說明、
沒有清單時寫明怎麼產生。資料用測試自己做的小檔（真的清單由 tools/third_party.py 在建置時產生）。"""

import json

from karastella_studio import licenses
from karastella_studio.app import build_main_window
from PySide6.QtWidgets import QDialog

DATA = {
    "v": 1,
    "entries": [
        {"name": "Karastella", "version": "", "license": "MIT OR Apache-2.0", "source": "", "kind": "self", "texts": [], "note": ""},
        {"name": "demo-crate", "version": "1.2.3", "license": "MIT", "source": "https://example.invalid/demo", "kind": "rust", "texts": [{"file": "LICENSE-MIT", "text": "t1"}], "note": ""},
        {"name": "bare-crate", "version": "0.1.0", "license": "MIT", "source": "", "kind": "rust", "texts": [], "note": ""},
        {"name": "PySide6-Essentials", "version": "6.11.2", "license": "LGPL-3.0-only", "source": "https://download.qt.io/", "kind": "qt", "texts": [], "note": "lgpl_missing"},
    ],
    "texts": {"t1": "Permission is hereby granted (sample text)."},
}


def test_dialog_lists_entries_and_texts(qtbot, language, tmp_path, monkeypatch):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    folder = tmp_path / "licenses"
    folder.mkdir()
    (folder / "licenses.json").write_text(json.dumps(DATA), encoding="utf-8")
    win.program_dir = tmp_path
    seen = {}

    def look(d):
        seen["rows"] = d.list.count()
        d.list.setCurrentRow(1)
        seen["crate"] = d.text.toPlainText()
        d.list.setCurrentRow(2)
        seen["bare"] = d.text.toPlainText()
        d.list.setCurrentRow(3)
        seen["qt"] = d.text.toPlainText()
        seen["menu"] = [a.objectName() for a in d.build_context_menu().actions()]
        return QDialog.DialogCode.Accepted

    monkeypatch.setattr(licenses.Licenses, "run", staticmethod(look))
    win.commands.action("help.licenses").trigger()
    assert seen["rows"] == 4
    assert "Permission is hereby granted" in seen["crate"] and "LICENSE-MIT" in seen["crate"] and "example.invalid" in seen["crate"]
    assert "沒有附授權檔" in seen["bare"]
    assert "LGPLv3" in seen["qt"] and "待附" in seen["qt"]
    assert seen["menu"] == ["licenses.menu.copy"]


def test_missing_data_says_how_to_build_it(qtbot, language, tmp_path, monkeypatch):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.program_dir = tmp_path
    seen = {}
    monkeypatch.setattr(licenses.Licenses, "run", staticmethod(lambda d: seen.setdefault("text", d.text.toPlainText())))
    win.commands.action("help.licenses").trigger()
    assert "cargo xtask studio" in seen["text"]


def test_launch_lyrics_starts_it(qtbot, language, cross_app_messages):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    assert win.commands.action("tools.launchLyrics").isEnabled()
    win.commands.action("tools.launchLyrics").trigger()
    # 桌面歌詞沒在執行：啟動它（已在執行時是叫出它的控制面板）
    assert cross_app_messages["sent"][-1] == ("lyrics", "activate", {})
    assert cross_app_messages["launched"][-1] == ("lyrics", [])
    assert "桌面歌詞" in win.statusBar().currentMessage()
