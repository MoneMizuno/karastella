"""讀音自動推測的辭典在背景載入（design/auto-reading §2.6）：只載一次、排隊的都回、失敗回代碼、失敗後可以重載。"""

from pathlib import Path

import pytest
from karastella_qt import dictionary

DICT = Path(__file__).resolve().parents[2] / "target" / "dictionary"


def test_dev_location_and_env(monkeypatch, tmp_path):
    monkeypatch.delenv(dictionary.DICT_ENV, raising=False)
    monkeypatch.setattr(dictionary.karastella, "program_dir", lambda: None)
    assert dictionary.dictionary_dir() == DICT
    # 開發版的「程式資料夾」是 python.exe 所在的資料夾，那裡沒有辭典：用工作區建好的
    monkeypatch.setattr(dictionary.karastella, "program_dir", lambda: str(tmp_path))
    assert dictionary.dictionary_dir() == (DICT if (DICT / "SHA256SUMS").is_file() else tmp_path / "dictionary")
    # 正式版：程式資料夾裡有就用它的
    (tmp_path / "dictionary").mkdir()
    (tmp_path / "dictionary" / "SHA256SUMS").write_text("", encoding="utf-8")
    assert dictionary.dictionary_dir() == tmp_path / "dictionary"
    monkeypatch.setenv(dictionary.DICT_ENV, str(tmp_path / "x"))
    assert dictionary.dictionary_dir() == tmp_path / "x"


def test_loads_once_for_everyone_waiting(qtbot):
    if not (DICT / "SHA256SUMS").is_file():
        pytest.skip("沒有辭典（cargo xtask dict）")
    d = dictionary.Dictionary(DICT)
    got = []
    d.request(lambda e: got.append(("a", e)), lambda c, m: got.append(("fail", c)))
    d.request(lambda e: got.append(("b", e)), lambda c, m: got.append(("fail", c)))
    assert d.loading
    qtbot.waitUntil(lambda: len(got) == 2, timeout=30000)
    assert [g[0] for g in got] == ["a", "b"] and got[0][1] is got[1][1]
    assert not d.loading and d.progress() == 1.0 and d.error is None
    # 載好了：馬上回同一份
    d.request(lambda e: got.append(("c", e)), lambda c, m: None)
    assert got[-1] == ("c", got[0][1])


def test_missing_then_retry(qtbot, tmp_path):
    d = dictionary.Dictionary(tmp_path / "none")
    fails = []
    d.request(lambda e: None, lambda c, m: fails.append(c))
    qtbot.waitUntil(lambda: bool(fails), timeout=10000)
    assert fails == ["missing"] and d.error[0] == "missing" and d.engine is None
    # 失敗過的下次要時重新載
    d.request(lambda e: None, lambda c, m: fails.append(c))
    assert d.loading
    qtbot.waitUntil(lambda: len(fails) == 2, timeout=10000)


def test_cancel(qtbot):
    d = dictionary.Dictionary(DICT)
    fails = []
    d.request(lambda e: None, lambda c, m: fails.append(c))
    d.cancel()
    qtbot.waitUntil(lambda: bool(fails), timeout=30000)
    assert fails == ["cancelled"]


def test_shared_is_one():
    assert dictionary.shared() is dictionary.shared()
