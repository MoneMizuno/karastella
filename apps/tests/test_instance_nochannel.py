"""沒有通道的平台（macOS、Linux；PV-125）：Studio 開桌面歌詞、桌面歌詞開 Studio。
macOS 上原本 Studio 按「啟動桌面歌詞」只出「unsupported」、什麼都沒開。現在照設定資料夾的「執行中」記號判斷：
對方沒開就直接啟動，開著就寫明（不開第二個）。
⚠ 行程探測（os.kill(pid, 0)）一律換成假的：Windows 的 os.kill 會結束行程，測試絕不呼叫真的。
"""

import json

import pytest
from karastella_qt import instance


@pytest.fixture
def no_channel(monkeypatch, tmp_path):
    monkeypatch.setattr(instance, "send", lambda *a, **k: "unsupported")
    monkeypatch.setattr(instance.sys, "platform", "darwin")
    monkeypatch.setattr(instance, "CONFIG_DIR", tmp_path)
    launched = []
    monkeypatch.setattr(instance, "launch", lambda app, args: launched.append((app, args)) or "launched")
    alive = set()

    def kill(pid, sig):
        assert sig == 0, "只能探測，不能送訊號"
        if pid not in alive:
            raise ProcessLookupError(pid)

    monkeypatch.setattr(instance.os, "kill", kill)
    return tmp_path, launched, alive


def mark(folder, app, pid):
    (folder / f"running-{app}.json").write_text(json.dumps({"pid": pid, "started_at": "2000-01-01T00:00:00Z", "version": "0.1.0"}), encoding="utf-8")


def test_launches_when_the_other_is_not_running(no_channel):
    _folder, launched, _alive = no_channel
    assert instance.deliver("lyrics", "activate", []) == "launched"
    assert launched == [("lyrics", [])]


def test_stale_marker_still_launches(no_channel):
    folder, launched, _alive = no_channel
    mark(folder, "lyrics", 999_999)
    assert instance.deliver("lyrics", "open_settings", ["--open-settings=fonts"], page="fonts") == "launched"
    assert launched == [("lyrics", ["--open-settings=fonts"])]


def test_running_other_is_not_opened_twice(no_channel):
    folder, launched, alive = no_channel
    mark(folder, "studio", 4321)
    alive.add(4321)
    assert instance.deliver("studio", "open", ["a.lrc"], path="a.lrc") == instance.RUNNING_NO_CHANNEL
    assert launched == []


def test_messages_that_need_no_launch_are_skipped(no_channel):
    _folder, launched, _alive = no_channel
    assert instance.deliver("lyrics", "settings_changed", None, what="config") == "skipped"
    assert launched == []


def test_broken_marker_counts_as_not_running(no_channel):
    folder, launched, _alive = no_channel
    (folder / "running-lyrics.json").write_text("{not json", encoding="utf-8")
    assert instance.deliver("lyrics", "activate", []) == "launched"


def test_windows_never_probes(monkeypatch, tmp_path):
    monkeypatch.setattr(instance.sys, "platform", "win32")
    mark(tmp_path, "lyrics", 1234)
    monkeypatch.setattr(instance.os, "kill", lambda *a: pytest.fail("Windows 上不能呼叫 os.kill"))
    assert instance.other_running("lyrics", tmp_path) is False
