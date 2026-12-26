"""軟體圖示：官方建置與其他建置各用哪一套、每一套都齊、執行檔與檔案用的是同一套。"""

import importlib.util
import re
import struct
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
ICONS = ROOT / "apps" / "karastella_qt" / "icons"
SETS = ("ripple", "bird", "shell", "rings")


def sizes(ico):
    """`.ico` 裡每一張的寬。"""
    data = ico.read_bytes()
    reserved, kind, n = struct.unpack_from("<HHH", data)
    assert (reserved, kind) == (0, 1), ico
    return [data[6 + 16 * i] or 256 for i in range(n)]


@pytest.mark.parametrize("name", ["", *SETS])
def test_every_set_is_complete(name):
    for program in ("studio.ico", "lyrics.ico"):
        assert sizes(ICONS / name / program) == [16, 20, 24, 32, 40, 48, 64, 256]
    assert sizes(ROOT / "assets" / "icons" / name / "project.ico") == [16, 20, 24, 32, 40, 48, 64, 256]
    for tray in ("tray-on-dark.ico", "tray-on-light.ico"):
        assert sizes(ICONS / name / tray) == [16, 20, 24, 32, 40, 48, 64]
    assert (ICONS / name / "tray-mask.png").is_file()
    if name:
        assert (ROOT / "crates" / "karastella-ui-slint" / "android" / "icons" / f"{name}.png").is_file()


def test_the_lists_agree_everywhere():
    """名單寫在四個地方（核心、建置腳本、產生工具、發行工具）：要一樣，第一套是預設。"""
    want = ", ".join(f'"{s}"' for s in SETS)
    for place in ("crates/karastella-core/src/brand.rs", "tools/winres.rs", "tools/make_icons.py", "tools/release.py"):
        text = (ROOT / place).read_text(encoding="utf-8")
        found = re.findall(r'SETS[^=\n]*= [\[(]([^\])]*)[\])]', text)
        assert found == [want], place
    script = (ROOT / "crates" / "karastella-ui-slint" / "android" / "build.sh").read_text(encoding="utf-8")
    assert f"KARASTELLA_ICONS:-{SETS[0]}}}" in script


def test_windows_show_the_icons_of_this_build(qtbot):
    """測試不是官方建置：視窗與系統匣用的是其他建置的那一套，不是正式的。"""
    import karastella
    from karastella_qt import icons
    from PySide6.QtCore import QSize

    assert karastella.brand_icon_set() in SETS
    assert icons.HERE == ICONS / karastella.brand_icon_set()
    for kind in ("studio", "lyrics"):
        icon = icons.app_icon(kind)
        # 256 像素那一張是 PNG 壓縮的，也讀得出來
        assert {(s.width(), s.height()) for s in icon.availableSizes()} >= {(16, 16), (256, 256)}
        official = icons.QIcon(str(ICONS / f"{kind}.ico"))
        big = QSize(256, 256)
        assert icon.pixmap(big).toImage() != official.pixmap(big).toImage()
    assert not icons.tray_icon().isNull()


def test_the_release_only_carries_its_own_icons(tmp_path, monkeypatch):
    spec = importlib.util.spec_from_file_location("release_tool_icons", ROOT / "tools" / "release.py")
    tool = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(tool)

    def carried(official):
        out, made = tmp_path / f"{official}-{len(list(tmp_path.iterdir()))}", set()
        tool.place_apps(out, made, icons=tool.Names(official).icons)
        found = {p.relative_to(out / "app" / "karastella_qt" / "icons").as_posix() for p in out.rglob("icons/**/*") if p.is_file()}
        assert all(out / "app" / "karastella_qt" / "icons" / f in made for f in found)
        return found

    names = {"studio.ico", "lyrics.ico", "tray-on-dark.ico", "tray-on-light.ico", "tray-mask.png"}
    monkeypatch.delenv("KARASTELLA_ICONS", raising=False)
    assert carried(True) == names
    assert carried(False) == {f"ripple/{n}" for n in names}
    monkeypatch.setenv("KARASTELLA_ICONS", "shell")
    # 官方建置不受環境變數影響
    assert carried(True) == names
    assert carried(False) == {f"shell/{n}" for n in names}
    monkeypatch.setenv("KARASTELLA_ICONS", "star")
    with pytest.raises(tool.Fail, match="ripple、bird、shell、rings"):
        tool.Names(False)
