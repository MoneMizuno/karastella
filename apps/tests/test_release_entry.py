"""正式版的入口：程式資料夾只認第一個參數、交給核心、互相開啟與重開改走啟動程式。

核心的 `set_program_dir` 一個行程只能設一次，這裡換成假的模組，不動到這一輪測試的核心狀態。"""

import subprocess
import sys
from pathlib import Path

import pytest
from karastella_qt import instance, release

ROOT = Path(__file__).resolve().parents[2]
# conftest 的 cross_app_messages 會把 instance.launch 換成只記錄的版本；這裡要測真的那一個（收集時就先拿）
REAL_LAUNCH = instance.launch


class FakeCore:
    def __init__(self, ok=True, official=True):
        self.ok = ok
        self.official = official
        self.got = []
        self.app_ids = []

    def brand_executable(self, app):
        names = {"studio": "Karastella Studio.exe", "lyrics": "Karastella Lyrics.exe"}
        return names[app] if self.official else {"studio": "Lyric Studio.exe", "lyrics": "Desktop Lyrics.exe"}[app]

    def set_app_id(self, app_id):
        self.app_ids.append(app_id)
        return True

    def set_program_dir(self, path):
        self.got.append(path)
        return self.ok


@pytest.fixture
def launchers(monkeypatch):
    table = {}
    monkeypatch.setattr(instance, "LAUNCHER", table)
    return table


def test_only_the_first_argument_names_the_program_folder(tmp_path):
    argv = ["run_studio.py", f"--program-dir={tmp_path}", r"D:\a.lrc", r"--program-dir=C:\elsewhere"]
    assert release.take_program_dir(argv) == tmp_path
    assert argv == ["run_studio.py", r"D:\a.lrc", r"--program-dir=C:\elsewhere"]
    for bad in (["run_studio.py"], ["run_studio.py", r"D:\a.lrc", f"--program-dir={tmp_path}"]):
        with pytest.raises(release.StartError):
            release.take_program_dir(list(bad))
    with pytest.raises(release.StartError):
        release.take_program_dir(["run_studio.py", r"--program-dir=relative\dir"])
    with pytest.raises(release.StartError):
        release.take_program_dir(["run_studio.py", f"--program-dir={tmp_path / 'missing'}"])


def test_prepare_hands_the_folder_to_the_core_and_points_at_the_launchers(tmp_path, launchers):
    core = FakeCore()
    argv = ["run_lyrics.py", f"--program-dir={tmp_path}", "--open-settings"]
    program_dir, kwargs = release.prepare("lyrics", argv, core)
    assert program_dir == tmp_path and core.got == [str(tmp_path)] and core.app_ids == ["Karastella.Lyrics"]
    assert kwargs == {"argv": ["run_lyrics.py", "--open-settings"], "config_dir": None, "i18n_dir": tmp_path / "i18n", "program_dir": tmp_path}
    assert launchers == {"studio": tmp_path / "Karastella Studio.exe", "lyrics": tmp_path / "Karastella Lyrics.exe"}
    # 自行建置的版本：互相開啟照自己的檔名找
    release.prepare("studio", ["run_studio.py", f"--program-dir={tmp_path}"], FakeCore(official=False))
    assert launchers == {"studio": tmp_path / "Lyric Studio.exe", "lyrics": tmp_path / "Desktop Lyrics.exe"}
    with pytest.raises(release.StartError):
        release.prepare("lyrics", ["run_lyrics.py", f"--program-dir={tmp_path}"], FakeCore(ok=False))


def test_a_wrong_start_says_why_on_stderr(monkeypatch, capsys):
    monkeypatch.setattr(sys, "argv", ["run_studio.py"])
    assert release.start("studio") == 2
    # 測試用的核心模組是開發版（非官方建置）
    assert "Lyric Studio.exe" in capsys.readouterr().err


def test_the_other_program_is_started_through_its_launcher(tmp_path, launchers, monkeypatch):
    exe = tmp_path / "Karastella Lyrics.exe"
    exe.write_bytes(b"")
    launchers["lyrics"] = exe
    assert instance.launch_command("lyrics", ["--open-settings=fonts"]) == [str(exe), "--open-settings=fonts"]
    calls = []
    monkeypatch.setenv("QT_QPA_PLATFORM", "xcb")
    assert REAL_LAUNCH("lyrics", ["--open-settings"], popen=lambda cmd, **kw: calls.append((cmd, kw))) == "launched"
    ((cmd, kw),) = calls
    assert cmd == [str(exe), "--open-settings"] and kw["cwd"] == str(tmp_path) and "QT_QPA_PLATFORM" not in kw["env"]
    # 啟動程式不在：照實回報，不改用別的方式啟動
    launchers["lyrics"] = tmp_path / "gone.exe"
    assert REAL_LAUNCH("lyrics", [], popen=lambda cmd, **kw: calls.append(cmd)) == "failed:no_entry"


def test_restarting_studio_goes_through_its_launcher(tmp_path, launchers, monkeypatch):
    from karastella_studio import app as studio_app

    launchers["studio"] = tmp_path / "Karastella Studio.exe"
    calls = []
    monkeypatch.setattr(subprocess, "Popen", lambda args, **kw: calls.append(args))
    studio_app.relaunch([r"D:\w\new.ktnproj"])
    assert calls == [[str(tmp_path / "Karastella Studio.exe"), r"D:\w\new.ktnproj"]]


def test_the_release_entries_only_call_start():
    for app in ("studio", "lyrics"):
        text = (ROOT / "release" / "app" / f"run_{app}.py").read_text(encoding="utf-8")
        assert f'release.start("{app}")' in text
        assert "sys.path" not in text.split('"""', 2)[2]
