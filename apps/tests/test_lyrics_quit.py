"""桌面歌詞用視窗樣式時的結束：只有使用者按視窗的關閉鈕才存成「不顯示」。

結束程式時 Qt 也會對視窗送關閉事件；曾經把它當成使用者關的，下次啟動時就不顯示。
每一種結束方式都在子行程裡跑真的 main（`lyrics_quit_driver.py`），再啟動一次看有沒有顯示。"""

import json
import os
import subprocess
import sys
from pathlib import Path

import pytest
from karastella_qt.settings import Settings

HERE = Path(__file__).resolve().parent
pytestmark = pytest.mark.skipif(sys.platform != "win32", reason="用 Windows 的訊息")


def run(how, folder):
    out = folder / f"{how}.json"
    p = subprocess.run([sys.executable, "-I", "-B", "-X", "utf8", str(HERE / "lyrics_quit_driver.py"), how, str(folder / "config"), str(out)],
                       env=dict(os.environ), capture_output=True, timeout=60)
    assert out.is_file(), p.stderr.decode("utf-8", "replace")[-2000:]
    result = json.loads(out.read_text(encoding="utf-8"))
    assert "error" not in result, (result, p.stderr.decode("utf-8", "replace")[-2000:])
    return p.returncode, result


@pytest.mark.parametrize("how", ["button", "menu", "tray", "logoff", "closeapp", "language"])
def test_only_the_close_button_hides_the_lyrics_next_time(tmp_path, how):
    settings = Settings(tmp_path / "config")
    assert settings.save({"overlay.mode": "window"}).ok
    code, first = run(how, tmp_path)
    assert first["mode"] == "window" and first["shown"] and first["checked"], first
    assert code == (4 if how == "logoff" else 0), first
    if how == "button":
        assert first["after"] is False
    if how in ("logoff", "closeapp"):
        assert first["agreed"] == 1
    assert first["launched"] == (1 if how == "language" else 0)
    stays = how != "button"
    assert Settings(tmp_path / "config").load().get("overlay.visible") is not (not stays)
    _code, second = run("look", tmp_path)
    assert second["shown"] is stays and second["checked"] is stays, second
