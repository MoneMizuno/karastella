"""player-bridge 從通道到 Python：Python 自己當一個外掛，經具名管道（Linux 是抽象命名空間的 socket）送
協定訊息，看綁定層交出的事件。

通道名稱整個工作階段只有一個：桌面歌詞在執行時這裡略過（不搶它的名稱）；你自己的播放器裝了外掛、連進來時也略過
（外掛每 1 秒重試連線，開始時等 1.5 秒看有沒有人連進來）。
"""

import json
import socket
import sys
import threading
import time

import karastella
import pytest

pytestmark = pytest.mark.skipif(sys.platform not in ("win32", "linux"), reason="macOS 還沒有播放器的通道")


def lines(*objs):
    return b"".join(json.dumps(o, separators=(",", ":")).encode() + b"\n" for o in objs)


def connect():
    """連上正式的通道，回可以讀寫的檔案物件。"""
    name = karastella.bridge_pipe_name()
    if sys.platform == "win32":
        return open(name, "r+b", buffering=0)
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
        s.connect("\0" + name)
        return s.makefile("rwb", buffering=0)


def track(name):
    """播放器回報的路徑：這個平台的寫法。"""
    return ("C:\\Music\\" if sys.platform == "win32" else "/music/") + name


def start_server():
    """開正式名稱的伺服器；名稱被佔用或有別的播放器連進來時略過。"""
    server = karastella.BridgeServer.start()
    if server is None:
        pytest.skip("管道的名稱已經有人用（桌面歌詞在執行？）")
    end = time.monotonic() + 1.5
    while time.monotonic() < end:
        if any(json.loads(e).get("type") == "now_playing" or json.loads(e).get("sources") for e in server.take()):
            server.close()
            pytest.skip("你自己的播放器（裝了外掛）連進來了：它送的曲目會干擾這個測試，略過")
        time.sleep(0.05)
    return server


def wait_events(server, pred, timeout=5.0):
    seen = []
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        seen.extend(json.loads(s) for s in server.take())
        if pred(seen):
            return seen
        time.sleep(0.02)
    raise AssertionError(f"等不到：{seen}")


def test_adapter_messages_reach_python_and_welcome_comes_back():
    server = start_server()
    try:
        with connect() as pipe:
            t0 = karastella.mono_ms()
            pipe.write(
                lines(
                    {"v": 1, "type": "hello", "player": "fb2k", "adapter_version": "1.0.0"},
                    {"v": 1, "type": "now_playing", "path": "C:\\Music\\a.flac", "title": "T", "duration_ms": 180000},
                    {"v": 1, "type": "state", "state": "play"},
                    {"v": 1, "type": "position", "pos_ms": 1500, "mono_clock_ms": t0},
                )
            )
            # welcome 回來（不必等它就能送，這裡讀來確認）
            got = b""
            while not got.endswith(b"\n"):
                got += pipe.read(1)
            w = json.loads(got)
            assert w["type"] == "welcome" and w["accepted"] is True and w["versions"] == [1, 1]
            seen = wait_events(server, lambda s: any(e["type"] == "position" for e in s))
            kinds = [e["type"] for e in seen]
            assert "sources" in kinds and "active" in kinds
            np = next(e for e in seen if e["type"] == "now_playing")
            assert np["path"] == "C:\\Music\\a.flac" and np["duration_ms"] == 180000 and np["same_track"] is False
            assert next(e for e in seen if e["type"] == "state")["state"] == "play"
            pos = [e for e in seen if e["type"] == "position"][-1]
            assert pos["pos_ms"] == 1500 and abs(pos["mono_clock_ms"] - t0) < 1e-6
            # 一個時鐘：mono_ms 和外掛送的同一個基準，前後相差不大
            assert 0 <= karastella.mono_ms() - t0 < 60_000
            # 不合規的訊息：報 bad，不斷線；外掛的記錄交出來
            pipe.write(b'{"v":1,"type":"state","state":"dance"}\n')
            pipe.write(lines({"v": 1, "type": "log", "level": "warn", "code": "fb2k.test", "message": "m"}))
            seen = wait_events(server, lambda s: any(e["type"] == "log" for e in s))
            assert any(e["type"] == "bad" for e in seen)
            log = next(e for e in seen if e["type"] == "log")
            assert (log["player"], log["level"], log["code"]) == ("fb2k", "warn", "fb2k.test")
            pipe.write(lines({"v": 1, "type": "bye"}))
            seen = wait_events(server, lambda s: any(e["type"] == "disconnected" for e in s))
            assert any(e["type"] == "active" and e["conn"] is None for e in seen)
    finally:
        server.close()


def test_version_mismatch_is_rejected_with_a_reason():
    server = start_server()
    try:
        with connect() as pipe:
            pipe.write(lines({"v": 9, "type": "hello", "player": "fb2k"}))
            got = b""
            while not got.endswith(b"\n"):
                got += pipe.read(1)
            w = json.loads(got)
            assert (w["accepted"], w["reason"]) == (False, "version")
            seen = wait_events(server, lambda s: any(e["type"] == "rejected" for e in s))
            r = next(e for e in seen if e["type"] == "rejected")
            assert r["reason"] == "version" and r["plugin_older"] is False
            # 伺服器送完就關：之後讀到 EOF
            deadline = time.monotonic() + 3

            def drain():
                try:
                    while pipe.read(1):
                        pass
                except OSError:
                    pass

            t = threading.Thread(target=drain, daemon=True)
            t.start()
            t.join(max(0.0, deadline - time.monotonic()))
            assert not t.is_alive(), "伺服器沒有關閉連線"
    finally:
        server.close()


# ── 假播放器（tools/fakeplayer/，和正式外掛同一個共用用戶端）對真的桌面歌詞伺服器

ROOT = __import__("pathlib").Path(__file__).resolve().parents[2]
FAKE = ROOT / "target" / "adapters" / ("fakeplayer.exe" if sys.platform == "win32" else "fakeplayer")


class Fake:
    """一個假播放器行程；指令一行一個，做完回 ok。"""

    def __init__(self, *args):
        import subprocess

        assert FAKE.is_file(), f"找不到 {FAKE}；先執行 cargo xtask check（它會編好假播放器）"
        self.p = subprocess.Popen(
            [str(FAKE), *args],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            bufsize=1,
        )
        assert self.p.stdout.readline().strip() == "ready"

    def do(self, cmd):
        self.p.stdin.write(cmd + "\n")
        self.p.stdin.flush()
        return self.p.stdout.readline().strip()

    def quit(self):
        assert self.do("quit") == "ok"
        return self.p.wait(5)

    def kill(self):
        if self.p.poll() is None:
            self.p.kill()
            self.p.wait(5)


def test_fake_player_reaches_the_real_server():
    server = start_server()
    f = None
    try:
        f = Fake("--player", "fake", "--player-version", "9.9")
        assert f.do("meta title=Title") == "ok"
        assert f.do(r"np 30000 C:\Music\a.flac") == "ok"
        assert f.do("play") == "ok"
        seen = wait_events(server, lambda s: sum(e["type"] == "position" for e in s) >= 3)
        src = [e for e in seen if e["type"] == "sources"][-1]["sources"]
        me = next(x for x in src if x["pid"] == f.p.pid)
        assert (me["player"], me["player_version"], me["adapter_version"]) == ("fake", "9.9", "0.1.0")
        np = next(e for e in seen if e["type"] == "now_playing")
        assert (np["path"], np["title"], np["duration_ms"]) == (r"C:\Music\a.flac", "Title", 30000)
        assert any(e["type"] == "state" and e["state"] == "play" for e in seen)
        pos = [e for e in seen if e["type"] == "position"]
        assert pos[-1]["pos_ms"] >= pos[0]["pos_ms"]
        # 位置的時刻和桌面歌詞的時鐘同一個基準
        assert abs(karastella.mono_ms() - pos[-1]["mono_clock_ms"]) < 5000
        assert f.do("pause") == "ok"
        assert f.do("seek 10000") == "ok"
        seen = wait_events(server, lambda s: any(e["type"] == "seek" for e in s))
        assert any(e["type"] == "state" and e["state"] == "pause" for e in seen)
        assert next(e for e in seen if e["type"] == "seek")["pos_ms"] == 10000
        # 結束：送 bye、乾淨地關掉（結束碼 0＝kb_close 在時間內結束）
        assert f.quit() == 0
        wait_events(server, lambda s: any(e["type"] == "disconnected" for e in s))
    finally:
        if f is not None:
            f.kill()
        server.close()


def test_two_fake_players_are_numbered_and_the_last_to_play_is_active():
    server = start_server()
    a = b = None
    try:
        a, b = Fake("--player", "fake"), Fake("--player", "fake")
        assert a.do(r"np 10000 C:\a.flac") == "ok" and a.do("play") == "ok"
        # 事件一路累積（來源清單可能在任何一次等待裡到）
        seen = wait_events(server, lambda s: any(e["type"] == "position" for e in s))
        first = [e for e in seen if e["type"] == "active"][-1]["conn"]
        assert b.do(r"np 20000 C:\b.flac") == "ok" and b.do("play") == "ok"
        later = wait_events(server, lambda s: any(e["type"] == "active" and e["conn"] != first for e in s))
        seen += later
        src = [e for e in seen if e["type"] == "sources"][-1]["sources"]
        assert sorted(x["number"] for x in src if x["player"] == "fake") == [1, 2]
        # 作用來源換成 b：之後的曲目是 b 的
        assert any(e["type"] == "now_playing" and e["path"] == r"C:\b.flac" for e in later)
        assert a.quit() == 0 and b.quit() == 0
    finally:
        for f in (a, b):
            if f is not None:
                f.kill()
        server.close()
