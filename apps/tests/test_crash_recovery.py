"""崩潰後復原的完整流程（design/dialogs §3.2）：真的啟動 Studio、真的不收尾就結束，再啟動。

1. 開歌詞檔、改一下、寫自動存檔，然後行程直接結束（`os._exit`，不收尾＝當機）：「執行中」記號留著。
2. 再啟動：寫明「上次沒有正常結束」、清單列出那一份；復原後是原來的歌詞檔、算未存變更；之後正常結束
   （不儲存）——記號清掉、那一份自動存檔刪掉。
3. 再啟動：上次正常結束、沒有清單。

每一階段是獨立的子行程（`crash_driver.py`），單一執行個體換成「不搶」，不會碰到你正在用的 Studio；用 Qt 的
offscreen 平台，不開真的視窗。
"""

import json
import os
import subprocess
import sys
from pathlib import Path

from karastella_qt.settings import Settings

HERE = Path(__file__).resolve().parent
LYRICS = "[00:01.00]あいう\n[00:03.00]えお\n"


def run(phase, folder, lyric=None):
    out = folder / f"{phase}.json"
    args = [sys.executable, "-I", "-B", "-X", "utf8", str(HERE / "crash_driver.py"), phase, str(folder), str(out)]
    if lyric is not None:
        args.append(str(lyric))
    env = dict(os.environ)
    # 不開真的視窗：子行程的視窗會搶走前景，之後的畫面測試拿不到焦點（量到：有這項時全套兩次都有
    # 要焦點或播放時間的測試失敗、沒有時兩次全過）
    env["QT_QPA_PLATFORM"] = "offscreen"
    p = subprocess.run(args, env=env, capture_output=True, timeout=90)
    assert out.is_file(), p.stderr.decode("utf-8", "replace")[-2000:]
    result = json.loads(out.read_text(encoding="utf-8"))
    assert "error" not in result, (result, p.stderr.decode("utf-8", "replace")[-2000:])
    return p.returncode, result


def test_crash_then_recover_then_clean_start(tmp_path):
    work = tmp_path / "work"
    work.mkdir()
    settings = Settings(tmp_path / "config")
    assert settings.save({"general.workdir": str(work)}).ok
    lyric = work / "song.lrc"
    lyric.write_text(LYRICS, encoding="utf-8")

    code, crashed = run("crash", tmp_path, lyric)
    assert code == 3
    assert crashed["offered"] is False and crashed["dirty"] is True
    assert len(crashed["autosaves"]) == 1
    assert (tmp_path / "config" / "running-studio.json").exists()

    code, rec = run("recover", tmp_path)
    assert code == 0, rec
    assert rec["crashed"] is True and rec["listed"] == ["song.lrc"]
    assert rec["path"] == "song.lrc" and rec["dirty"] is True
    assert rec["autosaves_before_quit"] == crashed["autosaves"]
    # 正常結束（不儲存）：記號清掉、那一份刪掉；原來的歌詞檔沒被動過
    assert rec["running_marker"] is False and rec["autosaves_after"] == []
    assert lyric.read_text(encoding="utf-8") == LYRICS

    code, clean = run("clean", tmp_path)
    assert code == 0
    assert clean["crashed"] is False and clean["listed"] == []
    assert clean["running_marker"] is False
