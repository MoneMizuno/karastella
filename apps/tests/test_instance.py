"""單一執行個體：用測試專用的程式名稱，不撞到真的 Studio。"""

import sys
import threading

import karastella
import pytest
from karastella_qt import instance

pytestmark = pytest.mark.skipif(sys.platform != "win32", reason="macOS、Linux 還沒有兩個程式之間的通道")

APP = "kotonohapytest"


def test_second_claim_hands_off_and_the_first_receives(qtbot):
    first = instance.claim(APP)
    assert first.server is not None and not first.handed_off
    got = []
    listener = instance.Listener(first.server, on_activate=lambda: got.append(("activate", None)), on_open=lambda p: got.append(("open", p)))
    try:
        result = {}

        def second():
            result["claim"] = instance.claim(APP, [r"D:\work\song.lrc"])

        t = threading.Thread(target=second)
        t.start()
        qtbot.waitUntil(lambda: bool(got), timeout=5000)
        t.join(5)
        assert result["claim"].handed_off
        assert got == [("open", r"D:\work\song.lrc")]
        # 沒有檔就是切到前景
        got.clear()
        karastella.instance_send(APP, "activate", None, 2000)
        qtbot.waitUntil(lambda: bool(got), timeout=5000)
        assert got == [("activate", None)]
    finally:
        listener.close()
    # 關掉之後名稱放出來：可以再搶到
    again = instance.claim(APP)
    assert again.server is not None
    again.server.close()


def test_bad_messages_are_refused():
    with pytest.raises(ValueError):
        karastella.instance_send(APP, "quit", None, 100)
    with pytest.raises(OSError) as e:
        karastella.instance_send(APP, "activate", None, 100)
    assert e.value.args[0] == "no_server"
