"""兩個程式之間（design/lyrics-ui §12 的兩項驗收）：
- 兩個程式同時改設定不互相蓋掉（兩個行程同時寫；設定模組加鎖、重讀、只合併這次改的鍵）。
- Studio 與桌面歌詞互相開啟：沒在執行（啟動對方，要求放在命令列）、已在執行（送訊息）、同一個檔已開（只切到前景）、
  嵌入的歌詞（Studio 自己取出、開成工作目錄裡還沒有的檔名）。
訊息一律不真的送出（conftest 的 `cross_app_messages`）。"""

import os
import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]

WRITER = r"""
import sys
from pathlib import Path
sys.path[:0] = [sys.argv[1], sys.argv[2]]
from karastella_qt.settings import Settings
s = Settings(Path(sys.argv[3]))
who = sys.argv[4]
for i in range(40):
    change = {f"overlay.test_{who}_{i}": i, f"overlay.shared_{who}": i}
    for _ in range(10):
        r = s.save(change)
        if r.ok or "io.locked" not in r.detail:
            break
        # 加鎖最多等 2 秒（settings 規格的值）：硬碟很忙、另一邊連著寫時會等不到。這裡要看的是改動有沒有互相蓋掉，等不到就再寫
    assert r.ok, r
"""


def test_two_processes_writing_at_once_keep_each_others_changes(tmp_path):
    from karastella_qt.settings import Settings

    site = os.environ.get("KARASTELLA_SITE", str(ROOT / "target" / "studio" / "site-testing"))
    script = tmp_path / "writer.py"
    script.write_bytes(WRITER.encode("utf-8"))
    cfg = tmp_path / "config"
    cfg.mkdir()
    procs = [
        subprocess.Popen([sys.executable, "-I", "-B", str(script), site, str(ROOT / "apps"), str(cfg), who], stderr=subprocess.PIPE)
        for who in ("studio", "lyrics")
    ]
    for p in procs:
        _out, err = p.communicate(timeout=120)
        assert p.returncode == 0, err.decode("utf-8", "replace")
    loaded = Settings(cfg).load()
    for who in ("studio", "lyrics"):
        for i in range(40):
            assert loaded.get(f"overlay.test_{who}_{i}") == i, (who, i)
        assert loaded.get(f"overlay.shared_{who}") == 39


@pytest.fixture
def win(qtbot, tmp_path):
    from karastella_qt.settings import Settings
    from karastella_qt.workdir import Workdir
    from karastella_studio.app import build_main_window

    w = build_main_window(tmp_path / "config", settings=Settings(tmp_path / "config"))
    qtbot.addWidget(w)
    wd = tmp_path / "work"
    wd.mkdir()
    w.workdir = Workdir(wd, "ok")
    return w


def test_open_when_studio_is_not_running_launches_it(cross_app_messages, tmp_path):
    from karastella_qt import instance

    lrc = str(tmp_path / "a.lrc")
    assert instance.deliver("studio", "open", [lrc, "--audio=x"], path=lrc) == "launched"
    assert cross_app_messages["launched"] == [("studio", [lrc, "--audio=x"])]


def test_open_same_file_only_brings_to_front(win, monkeypatch, tmp_path):
    lrc = tmp_path / "work" / "a.lrc"
    lrc.write_text("[00:01.00]x\n", encoding="utf-8")
    opened = []
    monkeypatch.setattr(win.document, "open_path", lambda p, **kw: opened.append(p))
    # 已經開著同一個檔
    import karastella

    win.document._use(karastella.Session.open(str(lrc)))
    loaded = []
    monkeypatch.setattr(win.transport, "load_path", lambda p: loaded.append(p))
    audio = tmp_path / "a.flac"
    audio.write_bytes(b"x")
    win.messages.open(str(lrc), str(audio))
    assert opened == []
    # 專案還沒有音檔：一併載入
    assert loaded == [str(audio)]
    # 不同的檔：照一般「開啟」處理
    win.messages.open(str(tmp_path / "work" / "b.lrc"))
    assert opened == [str(tmp_path / "work" / "b.lrc")]


def test_open_options_page_and_workdir(win, monkeypatch):
    pages = []
    monkeypatch.setattr(win.options, "open", lambda page=None: pages.append(page))
    win.messages.open_options("general")
    win.messages.open_options("not_a_page")
    assert pages == ["general"]
    triggered = []
    win.commands.action("file.workdir.change").triggered.connect(lambda: triggered.append(1))
    monkeypatch.setattr("karastella_qt.workdir.choose", lambda *a, **k: None)
    win.messages.open_options("workdir")
    assert triggered == [1]


def id3_with_lyrics(text):
    """最小的 ID3v2.4：一個 USLT 框（UTF-8、jpn、空的描述）＋幾個位元組的假音訊。"""

    def syncsafe(n):
        return bytes([(n >> 21) & 0x7F, (n >> 14) & 0x7F, (n >> 7) & 0x7F, n & 0x7F])

    body = b"\x03jpn\x00" + text.encode("utf-8")
    frame = b"USLT" + syncsafe(len(body)) + b"\x00\x00" + body
    return b"ID3\x04\x00\x00" + syncsafe(len(frame)) + frame + b"\xff\xfb\x90\x00" * 4


def test_import_embedded_opens_an_unused_name_in_the_workdir(win, monkeypatch, tmp_path):
    audio = tmp_path / "Song.mp3"
    audio.write_bytes(id3_with_lyrics("[00:01.00]あ\n"))
    (tmp_path / "work" / "Song.lrc").write_text("old", encoding="utf-8")
    got = []
    monkeypatch.setattr(win.document, "open_path", lambda p, data=None, **kw: got.append((p, data)))
    win.messages.import_embedded(str(audio))
    assert len(got) == 1
    name, data = got[0]
    # 已經有 Song.lrc：不蓋掉，用下一個沒有的名稱；內容是音檔裡的歌詞（不經通道傳）
    assert Path(name).name == "Song (2).lrc" and Path(name).parent == tmp_path / "work"
    assert data is not None and "あ".encode("utf-8") in data
    # 讀不出歌詞的音檔：寫明，不開
    plain = tmp_path / "plain.mp3"
    plain.write_bytes(b"\xff\xfb\x90\x00" * 8)
    win.messages.import_embedded(str(plain))
    assert len(got) == 1
    assert "沒有可讀取的歌詞" in win.statusBar().currentMessage()
