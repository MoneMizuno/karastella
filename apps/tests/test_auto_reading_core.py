"""讀音自動推測的綁定（design/auto-reading §2.2～§2.6）：辭典的背景載入（進度、取消、少檔）、提示列的行數、
預覽（辭典與我的讀音表）、套用一個復原步驟、預覽之後改過文件就擋。畫面另外測。"""

from pathlib import Path

import karastella
import pytest

ROOT = Path(__file__).resolve().parents[2]
DICT = ROOT / "target" / "dictionary"

LRC = "[00:01.00]今日は約束の日\n[00:05.00]空を見上げた\n[00:09.00]ラララ\n"


@pytest.fixture(scope="module")
def engine():
    if not (DICT / "SHA256SUMS").is_file():
        pytest.skip("沒有辭典（cargo xtask dict）")
    load = karastella.ReadingEngineLoad(str(DICT))
    assert load.progress() == 0.0
    e = load.run()
    assert load.progress() == 1.0
    return e


@pytest.fixture
def session(tmp_path):
    p = tmp_path / "song.lrc"
    p.write_text(LRC, encoding="utf-8")
    return karastella.Session.open(str(p))


def by_surface(preview):
    return {it["surface"]: it for it in preview["items"]}


def test_load_cancel_and_missing(tmp_path):
    load = karastella.ReadingEngineLoad(str(DICT))
    load.cancel()
    with pytest.raises(karastella.DictionaryFailed) as e:
        load.run()
    assert e.value.args[0] == "cancelled"
    with pytest.raises(karastella.DictionaryFailed) as e:
        karastella.ReadingEngineLoad(str(tmp_path / "none")).run()
    assert e.value.args[0] == "missing"


def test_count_follows_language(session):
    assert session.auto_reading_count("ja") == 2
    assert session.auto_reading_count("zh-Hant") == 0
    assert session.auto_reading_is_japanese("auto")


def test_preview_and_commit(engine, session):
    p = session.auto_reading_preview(engine)
    assert p["failed"] == 0 and p["skipped"] == []
    items = by_surface(p)
    yakusoku = items["約束"]
    assert yakusoku["candidates"][0] == "やくそく"
    assert yakusoku["source"] == "dictionary" and yakusoku["kinds"] >= 1
    assert yakusoku["same_song"] is None
    assert yakusoku["confidence"] in ("high", "mid", "low")
    assert yakusoku["at"] == (0, 0) and yakusoku["from"] == 3 and yakusoku["to"] == 5
    assert all(isinstance(it["line"], int) and it["line"] > 0 for it in p["items"])
    # 逐字讀音資料拆到每個字；送假名不算在漢字塊裡（見上げた → 見上）
    assert yakusoku["parts"] == [(0, 1, "やく"), (1, 2, "そく")]
    assert items["見上"]["candidates"] == ["みあ"]
    # 同寫法有好幾種讀法＝把握不高、預設不勾
    assert items["今日"]["candidates"][0] == "きょう" and not items["今日"]["checked"]
    assert yakusoku["checked"]

    picks = [
        (it["at"], it["from"], it["to"], it["candidates"][0], it["parts"]) for it in p["items"] if it["candidates"]
    ]
    r = session.auto_reading_commit(p["revision"], picks)
    assert r["results"] == [None] * len(picks)
    assert r["undo"][0] == "auto_reading"
    assert r["dirty"]
    # 套上之後兩行都算「已經有讀音」
    assert session.auto_reading_count("ja") == 0
    again = session.auto_reading_preview(engine)
    assert again["items"] == [] and len(again["skipped"]) == 2

    # 預覽之後改過文件：擋
    with pytest.raises(karastella.EditRefused) as e:
        session.auto_reading_commit(p["revision"], picks)
    assert e.value.args[0] == "stale"


def test_only_and_add(engine, session):
    p = session.auto_reading_preview(engine)
    first = p["items"][0]["line"]
    only = session.auto_reading_preview(engine, only=[first])
    assert {it["line"] for it in only["items"]} == {first}
    # 套第一行的一個，再從「跳過」區加回來：已經蓋住的字不再出現
    it = by_surface(only)["約束"]
    session.auto_reading_commit(only["revision"], [(it["at"], it["from"], it["to"], "やくそく", it["parts"])])
    skipped = session.auto_reading_preview(engine, only=[first])
    assert skipped["items"] == [] and skipped["skipped"] == [first]
    added = session.auto_reading_preview(engine, only=[first], add=[first])
    assert "約束" not in by_surface(added) and "今日" in by_surface(added)
    assert added["skipped"] == []


def test_my_table_wins(engine, session, tmp_path):
    store = karastella.ConfigStore.open(str(tmp_path / "config"), True)
    store.readings_learn("空", "から", "edited", "song-a")
    p = session.auto_reading_preview(engine, table=store, song="song-a")
    sora = by_surface(p)["空"]
    assert sora["candidates"][0] == "から"
    assert sora["source"] == "my_table" and sora["same_song"] is True and sora["kinds"] is None
    other = by_surface(session.auto_reading_preview(engine, table=store, song="song-b"))["空"]
    assert other["same_song"] is False
