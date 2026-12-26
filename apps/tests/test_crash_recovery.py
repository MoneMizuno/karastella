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

import karastella
import pytest
from karastella_qt.settings import Settings

HERE = Path(__file__).resolve().parent
LYRICS = "[00:01.00]あいう\n[00:03.00]えお\n"


def run(phase, folder, lyric=None, offscreen=True):
    out = folder / f"{phase}.json"
    args = [sys.executable, "-I", "-B", "-X", "utf8", str(HERE / "crash_driver.py"), phase, str(folder), str(out)]
    if lyric is not None:
        args.append(str(lyric))
    env = dict(os.environ)
    # 不開真的視窗：子行程的視窗會搶走前景，之後的畫面測試拿不到焦點（量到：有這項時全套兩次都有
    # 要焦點或播放時間的測試失敗、沒有時兩次全過）
    if offscreen:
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


windows = pytest.mark.skipif(sys.platform != "win32", reason="登出時的訊息是 Windows 的")


@pytest.fixture
def song(tmp_path):
    work = tmp_path / "work"
    work.mkdir()
    assert Settings(tmp_path / "config").save({"general.workdir": str(work)}).ok
    lyric = work / "song.lrc"
    lyric.write_text(LYRICS, encoding="utf-8")
    return lyric


@windows
@pytest.mark.parametrize("phase", ["logoff", "logoff-busy", "logoff-saved", "closeapp"])
def test_logging_off_keeps_the_unsaved_work(tmp_path, song, phase):
    """登出、關機、更新後自動重新開機、安裝程式關閉程式：系統不關視窗、也不等程式詢問。還沒存的變更留在自動存檔裡（最新的），
    下次啟動時列出來。打點中、對話框開著、背景正在寫比較舊的一份、寫到一半時存了專案又改了，也一樣。"""
    code, off = run(phase, tmp_path, song, offscreen=False)
    assert code == (0 if phase == "closeapp" else 4) and off["agreed"] == 1 and off["asked"] == 0, off
    assert len(off["autosaves"]) == 1 and off["running_marker"] is True, off
    assert off["leftover"] == off["autosaves"], "沒有寫到一半的暫存檔"
    late = phase in ("logoff-busy", "logoff-saved")
    if late:
        assert off["writing"] is True and off["still_writing"] is True, "登出時背景還在寫"
    if phase == "logoff-busy":
        assert off["modal"] is True
    if phase == "logoff-saved":
        assert off["saved"] is True
    saved = karastella.Session.open(str(song.parent / "autosave" / off["autosaves"][0]), workdir=str(song.parent))
    assert saved.rows(0, 1)[0][5] == (1030 if late else 1020), "最後一次的變更也在"

    code, rec = run("recover", tmp_path)
    assert code == 0 and rec["crashed"] is True and rec["dirty"] is True, rec
    assert rec["listed"] == ["song.kstproj" if phase == "logoff-saved" else "song.lrc"], rec
    assert rec["autosaves_after"] == [] and rec["running_marker"] is False


@windows
def test_logging_off_without_changes_is_a_normal_end(tmp_path, song):
    """沒有未存的變更：照正常結束，下次不跳出來。"""
    code, off = run("logoff-clean", tmp_path, song, offscreen=False)
    assert code == 4 and off["autosaves"] == [] and off["running_marker"] is False, off
    _code, clean = run("clean", tmp_path)
    assert clean["crashed"] is False and clean["listed"] == []


@windows
def test_logging_off_when_nothing_can_be_written_keeps_the_last_one(tmp_path, song):
    """寫不進去：先前寫的那一份不刪，下次照樣列出來。"""
    code, off = run("logoff-nowhere", tmp_path, song, offscreen=False)
    assert code == 4 and len(off["autosaves"]) == 1, off
    _code, rec = run("recover", tmp_path)
    assert rec["listed"] == ["song.lrc"]


@windows
def test_a_log_off_that_was_stopped_ends_normally_later(tmp_path, song):
    """登出被別的程式擋下來、繼續編輯：自動存檔照常更新；之後正常結束（問過、不儲存）時照舊刪掉。"""
    code, stay = run("stay", tmp_path, song, offscreen=False)
    assert code == 0 and stay["autosaves"] == stay["stayed"] and len(stay["stayed"]) == 1, stay
    assert stay["stayed_head"] == 1030, "擋下來之後的變更也寫進去了"
    assert stay["asked"] == 1 and stay["autosaves_after"] == [], stay
    assert not (tmp_path / "config" / "running-studio.json").exists()
