"""桌面歌詞讀設定（settings §8：`[overlay]` 是開放的表格，讀進來是整張表）。
修正：之前照「表格.鍵」的平面鍵找，存進設定檔的桌面歌詞設定（字級、時間偏移…）重開後讀不回來。
"""

from karastella_qt.settings import Loaded


def test_dotted_keys_reach_into_open_tables():
    loaded = Loaded("ok", {"output.format": "srt", "overlay": {"font_scale": 130, "player_offsets": {"fb2k": 15}}})
    assert loaded.get("output.format") == "srt"
    assert loaded.get("overlay.font_scale") == 130
    assert loaded.get("overlay.player_offsets.fb2k") == 15
    assert loaded.get("overlay.player_offsets.vlc") is None
    assert loaded.get("overlay.font_scale.x", "d") == "d"
    assert loaded.get("overlay") == {"font_scale": 130, "player_offsets": {"fb2k": 15}}
    assert loaded.get("preview.style") is None


def test_lyrics_reads_back_what_it_saved(qapp, tmp_path):
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings

    settings = Settings(tmp_path / "config")
    assert settings.save({"overlay.font_scale": 130, "overlay.offset_ms": 20, "overlay.player_offsets.fb2k": 15}).ok
    lyr = Lyrics(settings, None, None, tmp_path / "config", workdir=None, tray=False)
    try:
        assert lyr.conf("overlay.font_scale") == 130
        assert lyr._scale() == 130
        lyr.player = "fb2k"
        assert lyr.total_offset() == 20 + 15
        # 沒設過的照預設（foobar2000 以外的播放器沒有內建偏移）
        lyr.player = "other"
        assert lyr.total_offset() == 20
        lyr.set_scale(140)
        # 設定在背景排隊寫：讀檔之前先等寫完
        lyr.flush_settings()
        again = Lyrics(settings, None, None, tmp_path / "config", workdir=None, tray=False)
        try:
            assert again._scale() == 140
        finally:
            again.close()
    finally:
        lyr.close()


def test_your_font_list_is_used_and_a_missing_font_is_noted_once(qapp, tmp_path):
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings

    from PySide6.QtGui import QFontDatabase

    # 這台裝了的任一個字型（Windows 的 Meiryo、macOS 的 Hiragino 都不是每台都有）
    have = sorted(QFontDatabase.families())[0]
    settings = Settings(tmp_path / "config")
    assert settings.save({"overlay.script_font_map.ja": ["No Such Font", have], "overlay.script_font_map.latin": ["Also Missing"]}).ok
    lyr = Lyrics(settings, None, None, tmp_path / "config", workdir=None, tray=False)
    try:
        assert lyr.overlay.host.fonts is lyr.fonts
        assert lyr.fonts.missing_fonts == [("ja", "No Such Font"), ("latin", "Also Missing")]
        assert "overlay.font_missing" in lyr.notified
        assert lyr.fonts.families("ja") == [have]
    finally:
        lyr.close()


def test_intro_countdown_threshold(qapp, tmp_path):
    from karastella_lyrics.app import Lyrics
    from karastella_qt.settings import Settings

    settings = Settings(tmp_path / "config")
    lyr = Lyrics(settings, None, None, tmp_path / "config", workdir=None, tray=False)
    try:
        # 預設 5 秒（PV-84）
        assert lyr._countdown_ms() == 5000
        # 設定檔裡是毫秒；超過 600 秒、不是數字的當不顯示
        for value, expect in ((0, None), (8000, 8000), (2500, 2500), (2500.0, 2500), (True, None), ("5000", None), (-1, None), (600_000, 600_000), (600_001, None)):
            assert settings.save({"overlay.intro_countdown_ms": value}).ok
            assert lyr._countdown_ms() == expect, value
    finally:
        lyr.close()
