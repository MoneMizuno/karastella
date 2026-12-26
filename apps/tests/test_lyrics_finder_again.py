"""歌詞探索「做完再做一次」：讀的期間檔案變了——同一首先用剛讀好的那一份再重讀；換了歌——丟掉舊歌那一份。

背景工作用替身延後完成；讀檔本身換成替身（不碰磁碟）。
"""

import pytest
from karastella_lyrics import finder as finder_mod
from karastella_lyrics.finder import Finder, Result

SONG_A = {"title": "a", "path": "C:/music/a.flac"}
SONG_B = {"title": "b", "path": "C:/music/b.flac"}


@pytest.fixture
def setup(qtbot, monkeypatch):
    pending = []
    monkeypatch.setattr(finder_mod.jobs, "run", lambda work, done, failed: pending.append((work, done, failed)))
    f = Finder(None)
    monkeypatch.setattr(f, "_snapshot", dict)
    calls = []

    def work(song, _args, previous):
        calls.append((song["title"], previous is not None))
        return Result("ok", dict(song), reload=previous is not None, rows=3)

    monkeypatch.setattr(f, "_work", work)
    monkeypatch.setattr(f, "_watch_on", lambda r: None)
    loaded = []
    f.loaded.connect(loaded.append)

    def finish():
        w, done, _failed = pending.pop(0)
        done(w())

    return f, pending, finish, calls, loaded


def test_file_changed_while_reading_uses_the_result_then_rereads(setup):
    f, pending, finish, calls, loaded = setup
    f.find(SONG_A)
    assert len(pending) == 1
    # 讀的期間檔案變了
    f._refresh()
    assert len(pending) == 1
    finish()
    # 剛讀好的那份用上了，接著照最新的狀態重讀（帶著它比對）
    assert [r.song["title"] for r in loaded] == ["a"] and f.current is loaded[0]
    assert len(pending) == 1
    finish()
    assert calls == [("a", False), ("a", True)]
    assert len(loaded) == 2 and loaded[1].reload


def test_song_changed_while_reading_drops_the_old_song(setup):
    f, _pending, finish, calls, loaded = setup
    f.find(SONG_A)
    f.find(SONG_B)
    finish()
    assert loaded == [] and f.current is None
    finish()
    assert calls == [("a", False), ("b", False)]
    assert [r.song["title"] for r in loaded] == ["b"]
