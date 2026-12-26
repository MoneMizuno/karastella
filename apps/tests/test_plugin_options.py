"""外掛格式的選項（extension-and-abi §2.2 X-7）：匯出的寫選項、重新開啟的讀選項、選項「外掛」頁的預設值。

用公開的範例外掛（`cargo xtask check` 建到 target/examples/extensions/）；設定資料夾在 tmp 裡。
"""

from pathlib import Path

import karastella
import pytest
from karastella_qt.settings import Settings
from karastella_studio import export, options, reopen
from karastella_studio.app import build_main_window
from karastella_studio.plugin_options import PluginOptions, carried
from PySide6.QtWidgets import QCheckBox, QComboBox, QDialog, QSpinBox

ROOT = Path(__file__).resolve().parents[2]
EXAMPLES = ROOT / "target" / "examples" / "extensions"
LYRICS = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n"
ROWS = [
    ("unit", "時間單位 A&B", "enum", ["ms", "cs"], 0, 0, "cs"),
    ("strict", "嚴格", "bool", [], 0, 0, "true"),
    ("depth", "深度", "int", [], -5, 9, "-3"),
]


def test_the_form_shows_and_returns_every_kind(qtbot):
    w = PluginOptions("x")
    qtbot.addWidget(w)
    w.fill(ROWS)
    unit, strict, depth = (w.fields[k] for k in ("unit", "strict", "depth"))
    assert isinstance(unit, QComboBox) and isinstance(strict, QCheckBox) and isinstance(depth, QSpinBox)
    assert w.form.labelForField(unit).text() == "時間單位 A&&B", "外掛給的標籤不當成助記符"
    assert w.values() == {"unit": "cs", "strict": "true", "depth": "-3"}
    seen = []
    w.changed.connect(lambda: seen.append(w.values()))
    unit.setCurrentIndex(0)
    strict.setChecked(False)
    depth.setValue(20)
    assert seen[-1] == {"unit": "ms", "strict": "false", "depth": "9"} and len(seen) == 3
    w.fill([])
    assert w.values() == {} and w.form.rowCount() == 0


def test_remembered_values_are_used_only_when_they_still_fit():
    assert [r[6] for r in carried(ROWS, {"unit": "ms", "strict": "false", "depth": "9"})] == ["ms", "false", "9"]
    # 外掛換了版本：清單裡沒有、超出範圍、寫法不對的照原本
    assert [r[6] for r in carried(ROWS, {"unit": "s", "strict": "yes", "depth": "10"})] == ["cs", "true", "-3"]
    assert [r[6] for r in carried(ROWS, {"depth": 4, "gone": "1"})] == ["cs", "true", "-3"]
    # 外掛不收的寫法（正號、空白、全形）也照原本，不會變成 0
    for text in ("+5", " 5", "5 ", "５", "--5", ""):
        assert carried(ROWS, {"depth": text})[2][6] == "-3", text
    assert carried(ROWS, None) is ROWS


@pytest.fixture
def win(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    w = build_main_window(config_dir=tmp_path / "config", settings=Settings(tmp_path / "config"))
    qtbot.addWidget(w)
    lrc = tmp_path / "song.lrc"
    lrc.write_text(LYRICS, encoding="utf-8")
    w.document.open_path(lrc)
    qtbot.waitUntil(lambda: not w.document.busy, timeout=10_000)
    return w


class Fake:
    """假的外掛清單：只有一種有讀選項的格式。"""

    def format_options(self, fid, direction, _lang, _config=None):
        return ROWS if (fid, direction) == ("ext:x:one", "read") else []

    def formats_with_options(self):
        return [("ext:x:one", "One")]


def test_reopen_shows_the_read_options_of_the_chosen_format(qtbot, win, monkeypatch):
    """選到有讀選項的外掛格式才出現；按「重新開啟」時交給開檔。"""
    opened = []
    monkeypatch.setattr(win.document, "open_path", lambda path, **kw: opened.append(kw))
    monkeypatch.setattr(
        karastella,
        "reopen_report",
        lambda *_a, **_k: {"sha256": "0" * 64, "formats": [("ext:x:one", 900), ("a2", 100)], "remembered": None},
    )
    monkeypatch.setattr(karastella, "reopen_preview", lambda *_a: "")
    monkeypatch.setattr(reopen.ReopenDialog, "_format_names", lambda self: [])
    monkeypatch.setattr(win.document, "plugins", Fake())

    def pick(d):
        qtbot.waitUntil(lambda: d.report is not None, timeout=5000)
        d.select("a2")
        assert d.options_box.isHidden() and d.options.values() == {}
        d.select("ext:x:one")
        assert not d.options_box.isHidden()
        d.options.fields["unit"].setCurrentIndex(0)
        return QDialog.DialogCode.Accepted

    monkeypatch.setattr(reopen.Reopen, "run", staticmethod(pick))
    win.commands.action("file.reopenAs.format").trigger()
    assert opened == [{"format": "ext:x:one", "plugin_options": {"unit": "ms", "strict": "true", "depth": "-3"}}]


def test_the_options_page_writes_the_defaults(qtbot, win, monkeypatch):
    monkeypatch.setattr(win.document, "plugins", Fake())

    def edit(d):
        w = d.plugin_defaults[("ext:x:one", "read")][0]
        w.fields["unit"].setCurrentIndex(0)
        w.fields["depth"].setValue(4)
        assert d.apply()
        # 套用過的不重寫
        assert d._plugin_changes() == []
        return QDialog.DialogCode.Accepted

    monkeypatch.setattr(options.Options, "run", staticmethod(edit))
    win.commands.action("tools.options").trigger()
    text = next(Path(win.document.config_dir).glob("*.toml")).read_text(encoding="utf-8")
    assert '[plugins.options."ext:x:one".read]' in text and 'unit = "ms"' in text and "depth = 4" in text
    assert "strict" not in text


@pytest.mark.skipif(not (EXAMPLES / "example-rust").is_dir(), reason="先跑 cargo xtask check 建範例外掛")
def test_export_offers_the_write_options(qtbot, win, monkeypatch):
    """匯出成外掛格式：「格式細節」多出外掛自己的寫選項，改了就照它寫。"""
    plugins = karastella.Plugins([str(EXAMPLES)])
    monkeypatch.setattr(win.document, "plugins", plugins)
    fid = next(f for f, _n, _e in plugins.write_formats() if plugins.format_options(f, "write", "en"))
    rows = plugins.format_options(fid, "write", "zh-Hant-TW")
    assert rows[0][:3] == ("trailing_newline", "最後一行後面換行", "bool") and rows[0][6] == "true"
    assert plugins.format_options(fid, "write", "fr")[0][1] == "Newline after the last line"
    d = export.ExportDialog(win, win.document)
    qtbot.addWidget(d)
    d.format_box.setCurrentIndex(d.format_box.findData("a2"))
    assert d.plugin_options.isHidden() and "plugin" not in d.choice()
    d.format_box.setCurrentIndex(d.format_box.findData(fid))
    assert d.choice()["plugin"] == {"trailing_newline": "true"}
    on = bytes(d.outcome["files"][0]["bytes"])
    d.plugin_options.fields["trailing_newline"].setChecked(False)
    off = bytes(d.outcome["files"][0]["bytes"])
    assert on.rstrip(b"\r\n") == off and on != off


@pytest.mark.skipif(not (EXAMPLES / "example-rust").is_dir(), reason="先跑 cargo xtask check 建範例外掛")
def test_the_next_export_starts_from_the_last_write_options(qtbot, win, monkeypatch, tmp_path):
    """匯出過之後再開對話框：同一種外掛格式的寫選項照上次選的；預設組「慣用輸出設定」照選項頁的預設。"""
    from karastella_qt.workdir import Workdir

    # 範例外掛的格式不保留逐字時間：答「仍要匯出」
    monkeypatch.setattr(export.plain, "confirm", lambda *_a, **_k: True)
    plugins = karastella.Plugins([str(EXAMPLES)])
    monkeypatch.setattr(win.document, "plugins", plugins)
    work = tmp_path / "work"
    work.mkdir()
    win.workdir = Workdir(work, "ok")
    fid = next(f for f, _n, _e in plugins.write_formats() if plugins.format_options(f, "write", "en"))
    d = export.ExportDialog(win, win.document)
    qtbot.addWidget(d)
    d.format_box.setCurrentIndex(d.format_box.findData(fid))
    d.plugin_options.fields["trailing_newline"].setChecked(False)
    d.path_edit.setText(str(work / "out.txt"))
    d.ok.click()
    assert (work / "out.txt").is_file(), d.summary.toPlainText()
    again = export.ExportDialog(win, win.document)
    qtbot.addWidget(again)
    assert again.fmt() == fid and again.choice()["plugin"] == {"trailing_newline": "false"}
    # 換成別的格式再換回來：一樣照上次的
    again.format_box.setCurrentIndex(again.format_box.findData("a2"))
    again.format_box.setCurrentIndex(again.format_box.findData(fid))
    assert again.choice()["plugin"] == {"trailing_newline": "false"}
    again._sync_plugin_options(habit=True)
    assert again.choice()["plugin"] == {"trailing_newline": "true"}
