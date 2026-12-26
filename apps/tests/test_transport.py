"""音檔的載入、播放、事件、專案裡的參照與重新定位（dialogs §3；studio-ui §1.5、§4）。

播放的測試用靜音的合成 WAV、音量設 0（不會發出聲音）；這台電腦沒有輸出裝置時略過。
"""

import hashlib
import sys
import time
import wave
from pathlib import Path

import karastella
import pytest
from karastella_qt.settings import Settings
from karastella_studio.app import build_main_window

ROOT = Path(__file__).resolve().parents[2]
LYRICS = "[00:00.50]<00:00.50>あ<00:01.00>い\n[00:01.50]<00:01.50>う<00:03.00>え\n"


def make_wav(path, seconds, rate=48_000, channels=1):
    with wave.open(str(path), "wb") as w:
        w.setnchannels(channels)
        w.setsampwidth(2)
        w.setframerate(rate)
        w.writeframes(b"\x00\x00" * channels * int(seconds * rate))
    return path


def has_output():
    try:
        return bool(karastella.audio_devices())
    except karastella.AudioFailed:
        return False


needs_output = pytest.mark.skipif(not has_output(), reason="這台電腦沒有音訊輸出裝置")


def failed_code(fn):
    with pytest.raises(karastella.AudioFailed) as e:
        fn()
    return e.value.args[0]


def test_load_reports_hash_length_and_progress(tmp_path):
    wav = make_wav(tmp_path / "a.wav", 2.0)
    job = karastella.AudioLoad(str(wav))
    data = job.run()
    assert data.duration_ms == 2000 and data.channels == 1 and data.sample_rate == 48_000
    assert data.sha256 == hashlib.sha256(wav.read_bytes()).hexdigest()
    assert job.progress() == 1.0 and data.skipped_packets == 0
    # 換裝置用的：同一首、同樣的雜湊與長度
    again = data.for_device(None)
    assert (again.sha256, again.duration_ms) == (data.sha256, data.duration_ms)


def test_load_failures_have_codes(tmp_path):
    bad = tmp_path / "bad.mp3"
    bad.write_bytes(b"\x42" * 4096)
    assert failed_code(lambda: karastella.AudioLoad(str(bad)).run()) == "audio.decode_failed"
    assert failed_code(lambda: karastella.AudioLoad(str(tmp_path / "none.wav")).run()).startswith("io.")
    job = karastella.AudioLoad(str(make_wav(tmp_path / "c.wav", 1.0)))
    job.cancel()
    assert failed_code(job.run) == "cancelled"


def test_project_keeps_the_audio_reference(tmp_path):
    lrc = tmp_path / "song.lrc"
    lrc.write_text(LYRICS, encoding="utf-8")
    (tmp_path / "music").mkdir()
    wav = make_wav(tmp_path / "music" / "song.wav", 1.0)
    s = karastella.Session.open(str(lrc))
    assert s.audio() is None and not s.dirty
    s.set_audio(str(wav), "ab" * 32, 1000)
    assert s.dirty
    proj = tmp_path / "proj" / "p.ktnproj"
    proj.parent.mkdir()
    s.save(str(proj), str(tmp_path))
    assert not s.dirty
    back = karastella.Session.open(str(proj), workdir=str(tmp_path))
    a = back.audio()
    assert a["path"] == "../music/song.wav" and Path(a["absolute"]) == wav
    assert (a["sha256"], a["duration_ms"], a["file_name"]) == ("ab" * 32, 1000, "song.wav")
    # 先找相對路徑，再找絕對路徑
    assert [Path(c) for c in a["candidates"]] == [wav]
    back.audio_found(str(wav))
    assert not back.dirty


def wait_for(cond, timeout=5.0):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if cond():
            return True
        time.sleep(0.01)
    return False


@needs_output
def test_player_events_and_position(tmp_path):
    data = karastella.AudioLoad(str(make_wav(tmp_path / "e.wav", 0.6))).run()
    p = karastella.Player(data)
    p.set_gain(0.0)
    assert p.duration_ms == 600 and (p.event_handle is not None) == (sys.platform == "win32")
    events = []

    def seen(kind):
        events.extend(p.take_events())
        return any(k == kind for k, _ in events)

    p.seek(300)
    assert wait_for(lambda: seen("seeked"))
    assert abs(next(ms for k, ms in events if k == "seeked") - 300) < 1
    p.play()
    assert wait_for(lambda: seen("started"))
    # 播到曲尾：核心發 ended，之後不在播
    assert wait_for(lambda: seen("ended"), 5.0)
    # 事件在回呼算到曲尾時就發（比聽到早一個輸出延遲）；聽到的位置隨後也停下
    assert wait_for(lambda: not p.position()[1], 1.0)
    assert abs(next(ms for k, ms in events if k == "ended") - 600) < 1
    assert p.take_stopped() is None


def open_window(qtbot, language, tmp_path, lyrics=LYRICS):
    language("zh-Hant-TW")
    win = build_main_window()
    qtbot.addWidget(win)
    win.resize(1200, 700)
    win.show()
    win.transport.set_volume(0)
    lrc = tmp_path / "song.lrc"
    lrc.write_text(lyrics, encoding="utf-8")
    win.document.open_path(lrc)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    return win


def wait_state(qtbot, t, state, timeout=10_000):
    qtbot.waitUntil(lambda: t.state not in ("loading", "none") or state == "none", timeout=timeout)
    assert t.state == state


@needs_output
def test_studio_loads_plays_and_stops(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    t, reg = win.transport, win.commands
    assert "尚未載入音訊" in t.audio_label.text()
    # 沒有音訊時按播放：狀態列說明，不當掉
    reg.action("play.toggle").trigger()
    assert "尚未載入音訊" in win.statusBar().currentMessage()
    wav = make_wav(tmp_path / "s.wav", 3.0)
    t.load_path(wav)
    wait_state(qtbot, t, "ready")
    assert t.audio_label.text() == "s.wav" and "03.000" in t.time_label.text()
    assert "●" in win.windowTitle() and win.document.session.audio()["duration_ms"] == 3000
    assert "未校正" in t.device_label.text()
    t.seek(1000)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 1000) < 1, timeout=3000)
    reg.action("play.toggle").trigger()
    qtbot.waitUntil(lambda: t.position_ms() > 1100, timeout=3000)
    assert t.playing and t._timer.isActive()
    # 停止：回到這次播放的起點
    reg.action("play.stop").trigger()
    qtbot.waitUntil(lambda: not t.player.position()[1] and abs(t.position_ms() - 1000) < 1, timeout=3000)
    assert not t.playing
    # 播到曲尾：事件經事件物件回到主執行緒，計時器停下
    t.seek(2800)
    reg.action("play.toggle").trigger()
    qtbot.waitUntil(lambda: not t.playing, timeout=5000)
    assert not t._timer.isActive()


@needs_output
def test_seeking_while_paused_shows_the_new_place_at_once(qtbot, language, tmp_path):
    """停著跳位置：時間與播放頭馬上到新的位置，不停在上一次的——音訊時鐘差一個輸出延遲才走到（藍牙、USB 裝置可以差到半秒）。"""
    win = open_window(qtbot, language, tmp_path)
    t = win.transport
    t.load_path(make_wav(tmp_path / "s.wav", 3.0))
    wait_state(qtbot, t, "ready")
    seen = []
    t.positionChanged.connect(seen.append)
    for ms, text in ((1234, "01.234"), (500, "00.500"), (2000, "02.000")):
        t.seek(ms)
        assert text in t.time_label.text() and seen[-1] == ms
        # 核心回報「跳好了」、時鐘走到之後還是同一個位置
        qtbot.wait(120)
        assert text in t.time_label.text() and abs(seen[-1] - ms) < 1
    win.commands.action("play.stop").trigger()
    assert not t.playing


@needs_output
def test_playing_a_selection_just_before_the_playhead(qtbot, language, tmp_path):
    """播放中改播前面不到一秒半的一段：剛跳過去時時鐘還在舊的位置，不能當成已經播到結束而馬上停下來。"""
    win = open_window(qtbot, language, tmp_path)
    t = win.transport
    t.load_path(make_wav(tmp_path / "s.wav", 5.0))
    wait_state(qtbot, t, "ready")
    t.play_from(2500)
    qtbot.waitUntil(lambda: t.playing and t.position_ms() > 2600, timeout=3000)
    t.play_from(1600)
    t._stop_at = 2200.0
    t._update_time()
    assert t.playing and t.position_ms() < 1800
    # 照樣播到結束的地方才停
    qtbot.waitUntil(lambda: not t.playing, timeout=3000)
    assert 2150 <= t.position_ms() <= 2500


@needs_output
def test_speed_loop_and_volume(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    t, reg = win.transport, win.commands
    t.load_path(make_wav(tmp_path / "s.wav", 3.0))
    wait_state(qtbot, t, "ready")
    reg.action("play.speed.slower").trigger()
    assert t.rate == 0.75 and reg.action("play.speed.075").isChecked() and t.speed_box.currentText() == "0.75×"
    reg.action("play.speed.150").trigger()
    reg.action("play.speed.faster").trigger()
    assert t.rate == 1.5
    t.set_speed(1.1)
    assert t.speed_box.currentText() == "1.1×" and not any(reg.action(c).isChecked() for c in ("play.speed.100", "play.speed.125"))
    t.set_speed(1.0)
    # 只設 B 點不夠：A 點預設是 0；B 不在 A 之後就不設
    t.seek(500)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 500) < 1, timeout=3000)
    reg.action("play.loop.setA").trigger()
    reg.action("play.loop.setB").trigger()
    assert "B 點要在 A 點之後" in win.statusBar().currentMessage()
    t.seek(900)
    qtbot.waitUntil(lambda: abs(t.position_ms() - 900) < 1, timeout=3000)
    reg.action("play.loop.setB").trigger()
    assert reg.action("play.loop.enable").isChecked() and (t.loop_a, t.loop_b) == (500, 900)
    # 循環中播一陣子：一直在 A～B 之間
    reg.action("play.toggle").trigger()
    qtbot.wait(800)
    assert 480 <= t.position_ms() <= 920
    reg.action("play.loop.clear").trigger()
    assert not reg.action("play.loop.enable").isChecked() and t.loop_a is None
    reg.action("play.toggle").trigger()
    reg.action("play.volume.up").trigger()
    assert t.volume == 10 and t.volume_slider.value() == 10
    reg.action("play.volume.mute").setChecked(True)
    assert t._gain() == 0.0
    # 裝置選單：第一項是系統預設、目前勾的是它
    menu = win.menus["menu.play.device"]
    t._fill_devices(menu)
    first = menu.actions()[0]
    assert first.text() == "系統預設" and first.isChecked()


@needs_output
def test_surface_keys_only_on_the_lyrics_table(qtbot, language, tmp_path):
    from PySide6.QtCore import Qt
    from PySide6.QtWidgets import QLineEdit

    win = open_window(qtbot, language, tmp_path)
    t = win.transport
    t.load_path(make_wav(tmp_path / "s.wav", 3.0))
    wait_state(qtbot, t, "ready")
    table = win.document.table
    table.setFocus()
    qtbot.waitUntil(table.hasFocus, timeout=3000)
    qtbot.keyClick(table, Qt.Key.Key_Space)
    qtbot.waitUntil(lambda: t.playing, timeout=3000)
    qtbot.keyClick(table, Qt.Key.Key_Space)
    assert not t.playing
    # 時鐘回報的是「此刻聽到的位置」，錨點標的是送到喇叭的時刻（在未來）：剛按播放又馬上暫停時，排著的幾批還沒聽到，
    # 時鐘先說「不在播、停在 0」，那幾批播出來後位置才又往前一點。要等輸出路徑上排著的也都停住（settled）才算停住
    # （只看「不在播」時全套裡差了 10 ms，就是這段）
    qtbot.waitUntil(t.player.settled, timeout=3000)
    # 畫面上的位置由計時器跟著時鐘更新：再等它和時鐘一致、兩次讀到一樣（全套裡有一次差這一次更新的 10 ms）
    last = []

    def settled():
        last.append(t.position_ms())
        return len(last) >= 2 and last[-1] == last[-2] and abs(last[-1] - t.player.position()[0]) < 1

    qtbot.waitUntil(settled, timeout=3000)
    # 文字輸入框有焦點時，Space 與 Ctrl+→ 是它自己的
    edit = QLineEdit(win)
    edit.show()
    edit.setFocus()
    qtbot.waitUntil(edit.hasFocus, timeout=3000)
    before = t.position_ms()
    qtbot.keyClick(edit, Qt.Key.Key_Space)
    qtbot.keyClick(edit, Qt.Key.Key_Right, Qt.KeyboardModifier.ControlModifier)
    qtbot.wait(100)
    assert not t.playing and edit.text() == " " and abs(t.position_ms() - before) < 1
    # 全域的 Ctrl+P 在哪裡都有效
    qtbot.keyClick(edit, Qt.Key.Key_P, Qt.KeyboardModifier.ControlModifier)
    qtbot.waitUntil(lambda: t.playing, timeout=3000)
    win.commands.action("play.toggle").trigger()


def save_project(qtbot, win, tmp_path):
    proj = tmp_path / "p.ktnproj"
    win.workdir = type("W", (), {"path": tmp_path, "usable": True})()
    assert win.document._save_to(proj)
    return proj


@needs_output
def test_project_reopens_its_audio_or_reports_it_missing(qtbot, language, tmp_path, monkeypatch):
    win = open_window(qtbot, language, tmp_path)
    t = win.transport
    wav = make_wav(tmp_path / "s.wav", 3.0)
    t.load_path(wav)
    wait_state(qtbot, t, "ready")
    proj = save_project(qtbot, win, tmp_path)
    assert "●" not in win.windowTitle()
    # 重開：照記的位置找到、自動載入，不算改動
    win.document.open_path(proj)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    wait_state(qtbot, t, "ready")
    assert "●" not in win.windowTitle()
    # 音檔不見了：寫「遺失」，重新定位可以用
    moved = tmp_path / "moved.wav"
    wav.rename(moved)
    win.document.open_path(proj)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    assert t.state == "missing" and "音檔遺失：s.wav" in t.audio_label.text()
    # 狀態列說明的是找不到哪一個檔，不是「已開啟」
    assert "找不到" in win.statusBar().currentMessage() and "s.wav" in win.statusBar().currentMessage()
    assert win.commands.action("file.relinkAudio").isEnabled()
    # 同一個檔（雜湊相同）：直接綁定，算改動
    t._load(moved, "relink", win.document.session.audio())
    wait_state(qtbot, t, "ready")
    assert Path(win.document.session.audio()["absolute"]) == moved and "●" in win.windowTitle()
    assert not win.commands.action("file.relinkAudio").isEnabled()


@pytest.mark.skipif(sys.platform != "win32", reason="\\\\主機\\共用 是 Windows 的寫法")
def test_audio_on_another_host_waits_for_the_user(qtbot, language, tmp_path, monkeypatch):
    """專案檔寫著使用者沒有用過的主機上的音檔：不自動連過去（Windows 會送出登入資訊），寫明原因；放在工作目錄裡也一樣。
    使用者自己指定過那台主機上的音檔之後，就直接載入。"""
    at = r"\\kt-no-such-host\music\a.wav"
    given, work = tmp_path / "別人給的", tmp_path / "工作"
    given.mkdir()
    work.mkdir()
    lrc = given / "a.lrc"
    lrc.write_text(LYRICS, encoding="utf-8")
    s = karastella.Session.open(str(lrc))
    s.set_audio(at, "ab" * 32, 1000)
    s.save(str(given / "p.kstproj"), str(given))
    win = open_window(qtbot, language, work)
    looked = []
    real = Path.is_file
    monkeypatch.setattr(Path, "is_file", lambda self, *a, **k: looked.append(str(self)) or real(self, *a, **k))
    win.document.open_path(given / "p.kstproj")
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    ref = win.document.session.audio()
    assert win.transport.state == "missing" and str(ref["held_back"]) == at and ref["candidates"] == []
    assert at in win.statusBar().currentMessage()
    assert "●" not in win.windowTitle()
    # 存進工作目錄：還是要等使用者自己重新定位
    win.document.session.save(str(work / "p.kstproj"), str(work))
    back = karastella.Session.open(str(work / "p.kstproj"), workdir=str(work))
    assert str(back.audio()["held_back"]) == at and not back.audio()["candidates"]
    assert not [x for x in looked if "kt-no-such-host" in x]
    # 指定過同一台主機上的音檔之後：直接去找，之前標過的也不必再指定一次
    config = tmp_path / "用過的"
    settings = Settings(config)
    reopen = lambda: karastella.Session.open(str(work / "p.kstproj"), config_dir=str(config), workdir=str(work)).audio()  # noqa: E731
    assert str(reopen()["held_back"]) == at
    settings.host_used(r"\\KT-NO-SUCH-HOST\other\b.wav")
    again = reopen()
    assert again["held_back"] is None and [str(c) for c in again["candidates"]] == [at]


@needs_output
def test_relink_to_a_different_file_asks_first(qtbot, language, tmp_path, monkeypatch):
    win = open_window(qtbot, language, tmp_path)
    t = win.transport
    wav = make_wav(tmp_path / "s.wav", 3.0)
    t.load_path(wav)
    wait_state(qtbot, t, "ready")
    proj = save_project(qtbot, win, tmp_path)
    wav.unlink()
    win.document.open_path(proj)
    qtbot.waitUntil(lambda: not win.document.busy, timeout=10_000)
    assert t.state == "missing"
    other = make_wav(tmp_path / "other.wav", 2.0)
    asked = []
    monkeypatch.setattr(t, "confirm_mismatch", lambda data, expect: asked.append((data.duration_ms, expect["duration_ms"])) or False)
    t._load(other, "relink", win.document.session.audio())
    qtbot.waitUntil(lambda: t.state != "loading", timeout=10_000)
    # 長度不同：問過、不綁定
    assert asked == [(2000, 3000)] and t.data is None and "●" not in win.windowTitle()
    assert Path(win.document.session.audio()["absolute"]) == wav
    monkeypatch.setattr(t, "confirm_mismatch", lambda data, expect: True)
    t._load(other, "relink", win.document.session.audio())
    wait_state(qtbot, t, "ready")
    a = win.document.session.audio()
    assert Path(a["absolute"]) == other and a["duration_ms"] == 2000 and "●" in win.windowTitle()


def test_times_beyond_lists_lines_past_the_new_length(qtbot, language, tmp_path):
    win = open_window(qtbot, language, tmp_path)
    out = win.transport.times_beyond(2000)
    # 第 2 行的最後一個時間 3.000 超出 2 秒
    assert out == ["第 2 行：00:03.000"]
    assert win.transport.times_beyond(5000) == []
