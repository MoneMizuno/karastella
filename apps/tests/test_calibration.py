"""延遲校正（tap-flow §4、§8）：核心的判定、對話框的量測流程與存放。

量測用的滴答聲音量設 0（不發出聲音）；間隔縮短到 300 ms 讓測試快一點。這台電腦沒有輸出裝置時略過。
"""

import gc

import karastella
from karastella_qt.settings import Settings
from karastella_studio.app import build_main_window
from karastella_studio.calibration import COUNT, COUNT_IN, CalibrationDialog, result_text
from karastella_studio.tapping import calibration_ms
from PySide6.QtCore import Qt
from test_transport import needs_output


def clicks():
    return [1000.0 + i * 800.0 for i in range(20)]


def test_binding_judges_synthetic_taps():
    ok = karastella.calibrate(clicks(), 4, [c + 42 for c in clicks()[4:]])
    assert ok["verdict"] == "ok" and round(ok["offset_ms"]) == -42 and ok["valid"] == 16
    assert "校正 −42 ms" in result_text(ok) and "晚 42 ms" in result_text(ok)
    # 延遲 700 ms：擋下（tap-flow §8）
    far = karastella.calibrate(clicks(), 4, [c + 700 for c in clicks()[4:]])
    assert far["verdict"] == "out_of_range" and "650 ms" in result_text(far)
    few = karastella.calibrate(clicks(), 4, [c + 30 for c in clicks()[4:10]])
    assert few["verdict"] == "too_few" and "重測" in result_text(few)


@needs_output
def test_dialog_measures_and_stores_per_device(qtbot, language, tmp_path):
    language("zh-Hant-TW")
    settings = Settings(tmp_path / "config")
    win = build_main_window(settings=settings)
    qtbot.addWidget(win)
    win.show()
    dlg = CalibrationDialog(win, win.transport, settings, interval_ms=300)
    qtbot.addWidget(dlg)
    dlg.gain = 0.0
    dlg.show()
    qtbot.waitExposed(dlg)
    dlg.start_button.click()
    assert not gc.isenabled()
    p = dlg.player
    # 每一下聽到之後 40 ms 按 F（預備拍不按）
    for c in dlg.positions[COUNT_IN:]:
        qtbot.waitUntil(lambda c=c: (p.heard_ms(0.0) or 0) >= c + 40, timeout=5000)
        qtbot.keyClick(dlg.area, Qt.Key.Key_F)
    qtbot.waitUntil(lambda: dlg.measured is not None, timeout=8000)
    r = dlg.measured
    assert gc.isenabled()
    assert r["valid"] >= COUNT - 1 and r["verdict"] in ("ok", "jittery"), r
    # 晚了約 40 ms（輪詢的間隔會再晚一點）
    assert -90 <= r["offset_ms"] <= -35, r
    assert dlg.apply_button.isEnabled()
    dlg.apply_button.click()
    dev = dlg.device_id()
    stored = calibration_ms(settings, dev)
    assert stored == round(r["offset_ms"], 1)
    # 再量一次同一個裝置：取代、不重複
    entries = settings.load().get("audio.calibration")
    assert [e["device"] for e in entries].count(dev) == 1
