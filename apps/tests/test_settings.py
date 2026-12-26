"""設定模組（karastella_qt.settings）：資料夾在工作區的 target/ 裡（pytest 的 basetemp）。"""

import json
import sys

from karastella_qt.settings import Settings


def test_settings_load_and_save(tmp_path):
    s = Settings(tmp_path / "config")
    first = s.load()
    assert first.state == "ok" and first.values == {}
    r = s.save({"output.format": "srt", "editor.follow_playhead": False})
    assert r.ok, r
    back = s.load()
    assert back.get("output.format") == "srt"
    assert back.get("editor.follow_playhead") is False
    # 改回預設＝刪掉那個鍵
    assert s.save({"output.format": None}).ok
    assert s.load().get("output.format") is None
    text = (tmp_path / "config" / "karastella.toml").read_text(encoding="utf-8")
    assert "follow_playhead" in text


def test_an_invalid_value_is_refused_and_nothing_is_written(tmp_path):
    s = Settings(tmp_path / "config")
    r = s.save({"output.format": 12})
    assert not r.ok and r.code == "settings.invalid_value"
    assert not (tmp_path / "config" / "karastella.toml").exists()


def test_a_damaged_settings_file_is_read_only_until_reset(tmp_path):
    d = tmp_path / "config"
    d.mkdir()
    (d / "karastella.toml").write_bytes(b"[output\nformat = ")
    s = Settings(d)
    l = s.load()
    assert l.state == "corrupt" and not l.writable
    assert any(x["code"] == "settings.corrupt" for x in l.diagnostics)
    r = s.save({"output.format": "srt"})
    assert not r.ok and r.code == "settings.corrupt"
    saved, kept = s.reset_corrupt()
    assert saved.ok and kept.startswith("karastella.toml.broken-")
    assert (d / kept).read_bytes() == b"[output\nformat = "
    assert s.load().state == "ok"


def test_records_round_trip(tmp_path):
    s = Settings(tmp_path / "config")
    key = {"path": "D:/music/a.flac"}
    assert s.record("audio", key) is None
    assert s.remember("audio", key, {"lyric": "a.lrc"}).ok
    # 鍵的欄位順序不影響
    assert s.record("audio", {"path": "D:/music/a.flac"}) == {"lyric": "a.lrc"}
    entries, corrupt, diags = s.records("audio")
    assert len(entries) == 1 and not corrupt and diags == []
    assert s.forget("audio", key).ok
    assert s.record("audio", key) is None
    saved, kept = s.clear_records("audio")
    assert saved.ok and kept is None


def test_ui_state_and_pending(tmp_path):
    s = Settings(tmp_path / "config")
    assert s.ui_state() == ({}, None, [])
    assert s.save_ui_state({"recent": ["a.lrc"], "workspace": {"current": "AAAA"}}).ok
    assert s.ui_state()[0] == {"recent": ["a.lrc"], "workspace": {"current": "AAAA"}}
    assert s.add_pending_autosave(tmp_path / "autosave" / "s1.ktnproj", "s1").ok
    pending, _ = s.pending_autosaves()
    assert [p["session_id"] for p in pending] == ["s1"]
    assert s.remove_pending_autosave(tmp_path / "autosave" / "s1.ktnproj").ok
    assert s.pending_autosaves()[0] == []


def test_running_marker(tmp_path):
    s = Settings(tmp_path / "config")
    first = s.start_running("studio", "0.1.0")
    assert first.detectable and first.clean
    second = s.start_running("studio", "0.1.0")
    assert second.detectable and not second.clean
    assert second.previous["version"] == "0.1.0"
    assert s.finish_running("studio").ok
    assert s.start_running("studio", "0.1.0").clean
    marker = json.loads((tmp_path / "config" / "running-studio.json").read_text(encoding="utf-8"))
    assert marker["pid"] > 0


# ── 改名後的設定搬移（docs/design/branding.md §4）──


def test_old_settings_file_is_copied_in_the_same_folder(tmp_path):
    # 開發版、可攜版：資料夾不變，舊的 kotonoha.toml 複製一份成 karastella.toml（舊的保留），不另外提示
    d = tmp_path / "config"
    d.mkdir()
    (d / "kotonoha.toml").write_text('[output]\nformat = "srt"\n', encoding="utf-8")
    s = Settings(d)
    assert s.load().get("output.format") == "srt"
    assert (d / "kotonoha.toml").is_file()
    assert s.migration[0] == "none" and s.migration_notice() is None


def test_old_default_folder_is_copied_and_announced(tmp_path, monkeypatch):
    # 預設位置：%LOCALAPPDATA% 指到 pytest 的暫存資料夾（不碰這台電腦真正的設定資料夾）
    if not sys.platform.startswith("win"):
        return
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    old = tmp_path / "Kotonoha"
    (old / "records").mkdir(parents=True)
    (old / "kotonoha.toml").write_text('[output]\nformat = "ass"\n', encoding="utf-8")
    (old / "records" / "lyrics.json").write_text("{}", encoding="utf-8")
    path = Settings.default_path()
    assert path == tmp_path / "Karastella"
    s = Settings(path, default_location=True)
    assert s.migration[0] == "copied" and s.migration[1] == old
    assert s.load().get("output.format") == "ass"
    assert (path / "records" / "lyrics.json").is_file()
    assert (old / "kotonoha.toml").is_file(), "舊的資料夾保留"
    assert str(old) in s.migration_notice()
    # 第二次啟動：新的已經在，不再搬、不再提示
    again = Settings(path, default_location=True)
    assert again.migration[0] == "none" and again.migration_notice() is None
