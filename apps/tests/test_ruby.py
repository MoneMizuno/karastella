"""ルビ的畫法（PV-83）：親文字上方另一條、位置在親文字範圍的正中間、每一段照自己的時間掃；
這首有ルビ時沒有ルビ的行也預留那一條。合成的假名與常用字，不是歌詞。"""

import pytest
from karastella_qt.render.host import find_item
from test_render import host, wait  # noqa: F401 — 共用的 fixture

KAN, JI = "漢", "字"


def u(text, start, end, ruby=None):
    d = {"runs": [{"text": text, "font": "ja"}], "start": start, "end": end}
    if ruby:
        d["ruby"] = ruby
    return d


def view(units, ruby_reserve=1, role="main"):
    return {
        "v": 2,
        "reserve": {"main_reading": 0, "ruby": ruby_reserve, "simultaneous": 0, "simultaneous_reading": 0},
        "rows": [{"role": role, "units": units}],
    }


# 「あ」＋「漢」「字」：ルビ掛在第二個單位，範圍跨到第三個（UTF-16 的 1～3）
RUBY = [{"from": 1, "to": 3, "runs": [{"text": "かんじ", "font": "ja"}], "segs": [
    {"text": "かん", "start": 1400, "end": 1700},
    {"text": "じ", "start": 1700, "end": 2000},
]}]
UNITS = [u("あ", 1000, 1400), u(KAN, 1400, 1700, RUBY), u(JI, 1700, 2000)]


def ruby_segs(row):
    v = row.property("rubySegs")
    return v.toVariant() if hasattr(v, "toVariant") else v


def ruby_wipe(row):
    """ルビ掃到的位置＝外框的 x＋ルビ的範圍寬。"""
    return find_item(row, "rubyFrame").property("x") + row.property("rubyExtent")


def call(item, name, *args):
    from PySide6.QtCore import Q_ARG, Q_RETURN_ARG, QMetaObject, Qt

    return QMetaObject.invokeMethod(item, name, Qt.ConnectionType.DirectConnection, Q_RETURN_ARG("QVariant"), *(Q_ARG("QVariant", a) for a in args))


def test_ruby_sits_centred_over_its_base_and_sweeps_on_its_own_times(host):  # noqa: F811
    host.show(view(UNITS), 0, False)
    wait(50)
    row = host.row(0)
    segs = ruby_segs(row)
    assert [g["text"] for g in segs] == ["かん", "じ"]
    left, right = call(row, "posX", 1), call(row, "posX", 3)
    assert 0 < left < right
    width = segs[-1]["x"] + segs[-1]["w"] - segs[0]["x"]
    assert (segs[0]["x"] + width / 2) == pytest.approx((left + right) / 2, abs=0.5)
    # 兩段接著排
    assert segs[1]["x"] == pytest.approx(segs[0]["x"] + segs[0]["w"])
    # ルビ那一條在主歌詞上方：整列的高度多了那一條
    assert row.property("rubyHeight") > 0
    assert row.property("implicitHeight") == pytest.approx(row.property("rubyHeight") + row.property("bodyHeight"))
    # 掃光：1400 前ルビ沒動；1400 跳到第一段的左緣（還沒有字變色）；1700 掃完第一段；1850 第二段的一半；2000 全部
    host.sync(1399, False)
    assert ruby_wipe(row) == pytest.approx(0)
    host.sync(1400, False)
    assert ruby_wipe(row) == pytest.approx(segs[0]["x"], abs=0.5)
    host.sync(1700, False)
    assert ruby_wipe(row) == pytest.approx(segs[0]["x"] + segs[0]["w"], abs=0.5)
    host.sync(1850, False)
    assert ruby_wipe(row) == pytest.approx(segs[1]["x"] + segs[1]["w"] / 2, abs=0.5)
    host.sync(2500, False)
    assert ruby_wipe(row) == pytest.approx(segs[1]["x"] + segs[1]["w"], abs=0.5)


def test_rows_without_ruby_keep_the_band_when_the_song_has_ruby(host):  # noqa: F811
    host.show(view([u("あ", 0, 500)], ruby_reserve=1), 0, False)
    wait(30)
    with_band = host.row(0).property("implicitHeight")
    assert host.row(0).property("rubyHeight") > 0
    host.show(view([u("あ", 0, 500)], ruby_reserve=0), 0, False)
    wait(30)
    assert host.row(0).property("rubyHeight") == 0
    assert host.row(0).property("implicitHeight") < with_band
    # 不帶ルビ的角色（翻譯）不預留
    host.show(view([u("abc", 0, 500)], ruby_reserve=1, role="translation"), 0, False)
    wait(30)
    assert host.row(0).property("rubyHeight") == 0


def test_neighbouring_ruby_never_overlaps(host):  # noqa: F811
    # 兩個很窄的親文字各掛一份很長的ルビ：第二份往右推到第一份的結尾
    long1 = [{"from": 0, "to": 1, "runs": [{"text": "あ" * 6, "font": "ja"}], "segs": [{"text": "あ" * 6, "start": 0, "end": 500}]}]
    long2 = [{"from": 1, "to": 2, "runs": [{"text": "い" * 6, "font": "ja"}], "segs": [{"text": "い" * 6, "start": 500, "end": 900}]}]
    host.show(view([u(KAN, 0, 500, long1), u(JI, 500, 900, long2)]), 0, False)
    wait(50)
    segs = ruby_segs(host.row(0))
    assert len(segs) == 2
    assert segs[1]["x"] >= segs[0]["x"] + segs[0]["w"] - 0.01
    # 掃光的範圍至少到最右邊那一段的結尾
    assert host.row(0).property("rubyExtent") >= segs[1]["x"] + segs[1]["w"] - 0.01


def test_playing_sweeps_ruby_on_the_render_thread(qtbot, host):  # noqa: F811
    host.show(view(UNITS), 1400, True)
    row = host.row(0)
    segs = ruby_segs(row)
    # 播放中：不經主執行緒也會往前（約 300 ms 後第一段掃完）
    qtbot.waitUntil(lambda: ruby_wipe(row) >= segs[0]["x"] + segs[0]["w"] * 0.5, timeout=3000)


def test_a_ruby_after_a_gap_starts_sweeping_on_time_while_playing(host):  # noqa: F811
    """兩份ルビ之間隔著沒有ルビ的字時：播放中的動畫在後一份開始的那一刻先跳過空隙，再照它的時間掃
    （「振り仮名白一陣子才掃」：原本從前一份的結尾慢慢掃過空隙，後一份要晚一段才開始變色）。"""
    first = [{"from": 0, "to": 1, "runs": [{"text": "かん", "font": "ja"}], "segs": [{"text": "かん", "start": 0, "end": 300}]}]
    second = [{"from": 5, "to": 6, "runs": [{"text": "じ", "font": "ja"}], "segs": [{"text": "じ", "start": 800, "end": 1200}]}]
    units = [u(KAN, 0, 300, first), u("のあいだ", 300, 800), u(JI, 800, 1200, second)]
    host.show(view(units), 0, False)
    wait(50)
    row = host.row(0)
    segs = ruby_segs(row)
    gap_from, gap_to = segs[0]["x"] + segs[0]["w"], segs[1]["x"]
    assert gap_to - gap_from > 20, "測試要有明顯的空隙"
    steps = call(row, "plan", 0, 1)
    steps = steps.toVariant() if hasattr(steps, "toVariant") else steps
    # 在 800 毫秒（累計的時間）有一步 0 毫秒的跳躍：ルビ從前一份的結尾跳到後一份的左緣
    t = 0
    jump_at = None
    for s in steps:
        if s["ms"] == 0 and s["r0"] == pytest.approx(gap_from, abs=0.5) and s["r1"] == pytest.approx(gap_to, abs=0.5):
            jump_at = t
        t += s["ms"]
    assert jump_at == 800, steps
    # 跳之前，ルビ在空隙那段時間不動（停在前一份的結尾），不會慢慢掃過空隙
    for s in steps:
        if 300 <= sum(x["ms"] for x in steps[: steps.index(s)]) < 800 and s["ms"] > 0:
            assert s["r0"] == s["r1"] == pytest.approx(gap_from, abs=0.5)
    # 停住不播時也一樣：800 掃到後一份的左緣、1000 掃到一半
    host.sync(799, False)
    assert ruby_wipe(row) == pytest.approx(gap_from, abs=0.5)
    host.sync(1000, False)
    assert ruby_wipe(row) == pytest.approx(segs[1]["x"] + segs[1]["w"] / 2, abs=0.5)


@pytest.mark.parametrize("align", ["right", "alternate", "center", "left"])
def test_ruby_wider_than_the_whole_line_stays_inside_the_view(host, align):  # noqa: F811
    """ルビ整體比整行還寬（三個漢字上面七個假名）：推不回整行裡、凸到右邊外面，列的寬度照ルビ算，靠右時也不被視窗裁掉
    （例：右下那一行的ルビ右邊被切掉）。"""
    from PySide6.QtCore import QPointF

    host.root.setProperty("align", align)
    host.view.resize(700, 260)
    kana = [{"text": k, "start": 1000 + 100 * i, "end": 1100 + 100 * i} for i, k in enumerate("えいきゅうてき")]
    ruby = [{"from": 0, "to": 3, "runs": [{"text": "えいきゅうてき", "font": "ja"}], "segs": kana}]
    rows = [{"role": "main", "units": [u("漢字字", 1000, 1700, ruby)], "alt": True}]
    host.show({"v": 2, "reserve": {"main_reading": 0, "ruby": 1, "simultaneous": 0, "simultaneous_reading": 0}, "rows": rows}, 0, False)
    wait(50)
    row = host.row(0)
    segs = ruby_segs(row)
    extent = row.property("rubyExtent")
    assert segs[-1]["x"] + segs[-1]["w"] == pytest.approx(extent, abs=0.5)
    assert row.property("implicitWidth") >= extent - 0.5
    left = row.mapToScene(QPointF(0, 0)).x()
    right = row.mapToScene(QPointF(extent, 0)).x()
    assert left >= -0.5 and right <= host.view.width() + 0.5
